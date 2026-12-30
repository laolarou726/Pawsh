//! Toggleable smooth GPU-frame-paced animation & low-end PC performance plugin (`pawsh.motion`).
//!
//! Contributes:
//! - [`MotionPolicy`] provider (`provide_motion_policy` & `provide_motion_policy_for(os_reduce_motion)`)
//! - `Motion` Preferences tab (`Appearance` group, priority `35`) with 5 presets
//!   (`Ultra`, `Balanced`, `Low-End PC`, `Minimal`, `Off`), live interactive preview sandbox,
//!   OS reduced-motion mode, speed multiplier, FPS cap, and granular low-end toggles
//! - Command Palette actions (`Cycle Motion Preset`, `Toggle Low-End PC Motion Mode`,
//!   `Toggle Reduce Motion`, `Toggle Breathing Cursor`, `Open Motion Settings`)
//! - `--reduce-motion` and `--motion-preset` startup CLI flags
//!
//! When disabled, Core automatically falls back to [`MotionPolicy::instant()`] (0ms snaps,
//! zero animation-frame requests, low-power `530ms` binary cursor blink).

pub mod i18n;
pub mod settings_tab;

pub use pawsh_motion::{
    CURSOR_BINARY_TICK, CURSOR_BREATHING_TICK, EasingCurve, MotionPolicy, MotionPreset,
    MotionSettings, ReducedMotionMode, binary_cursor_blink, cursor_breathing_opacity,
    detect_os_reduce_motion, ease_in_out_cubic, ease_out_cubic, ease_out_quint,
};

use gpui_kit::{AnyElement, App, Window};
use pawsh_core::PluginId;
use pawsh_plugin_api::{
    CommandId, CommandSpec, HookFlags, HostAction, HostEvent, PawshPlugin, PluginActivateContext,
    PluginCapabilities, PluginCategory, PluginDeactivateContext, PluginInitContext, PluginManifest,
    PluginResult, SettingsSearchItem, SettingsSubSectionDescriptor, SettingsTabDescriptor,
};
use pawsh_ui::{IconName, UiPlugin, WorkspaceRenderView};
use std::any::Any;
use std::path::Path;
use std::sync::{Arc, RwLock};

/// Canonical plugin identifier for Pawsh's Motion plugin.
pub const PLUGIN_ID: &str = "pawsh.motion";

/// Preferences tab slug contributed to Core's Appearance section.
pub const TAB_MOTION: &str = "motion";

/// Command ID cycling through `Ultra -> Balanced -> Low-End -> Minimal -> Off`.
pub const CMD_CYCLE_PRESET: &str = "pawsh.motion.cycle_preset";

/// Command ID toggling directly between `Low-End PC` and the previous preset.
pub const CMD_TOGGLE_LOW_END: &str = "pawsh.motion.toggle_low_end";

/// Command ID toggling smooth scrolling across UI lists and terminal scrollback.
pub const CMD_TOGGLE_SMOOTH_SCROLLING: &str = "pawsh.motion.toggle_smooth_scrolling";

/// Command ID toggling `AlwaysReduce` vs `FollowSystem` inside `[plugins.settings."pawsh.motion"]`.
pub const CMD_TOGGLE_REDUCE_MOTION: &str = "pawsh.motion.toggle_reduce_motion";

/// Command ID toggling smooth sine-breathing cursor vs low-power binary blink.
pub const CMD_TOGGLE_CURSOR_BREATHING: &str = "pawsh.motion.toggle_cursor_breathing";

/// Command ID opening Preferences directly on the `Motion` tab.
pub const CMD_OPEN_SETTINGS: &str = "pawsh.motion.open_settings";

/// Backward-compatible alias for [`MotionSettings`].
pub type MotionConfig = MotionSettings;

/// Deserializes [`MotionSettings`] from a raw plugin TOML table, normalizing legacy v1
/// `reduce_motion = true` configs and clamping out-of-range values cleanly.
#[must_use]
pub fn motion_settings_from_toml(raw: Option<&toml::Value>) -> MotionSettings {
    let Some(value) = raw else {
        return MotionSettings::default();
    };
    match value.clone().try_into::<MotionSettings>() {
        Ok(cfg) => cfg.clamped(),
        Err(err) => {
            tracing::warn!(?err, "invalid pawsh.motion config; using defaults");
            MotionSettings::default()
        }
    }
}

/// Serializes [`MotionSettings`] into a [`toml::Value`] for [`HostAction::SavePluginConfig`].
#[must_use]
pub fn motion_settings_to_toml(settings: &MotionSettings) -> toml::Value {
    let normalized = settings.clamped();
    toml::Value::try_from(&normalized).unwrap_or_else(|_| toml::Value::Table(toml::Table::new()))
}

/// Resolves the effective [`MotionPolicy`] displayed by the `Motion` Preferences tab,
/// respecting host-level Core overrides (such as `[ui].reduce_motion = true`) when the
/// workbench has disabled motion globally.
#[must_use]
pub fn resolve_settings_tab_policy(
    settings: &MotionSettings,
    os_reduce_motion: bool,
    host_motion: &MotionPolicy,
    host_reduce_motion: bool,
) -> MotionPolicy {
    if host_reduce_motion && !host_motion.enabled {
        *host_motion
    } else {
        MotionPolicy::from_settings(settings, os_reduce_motion)
    }
}

/// Returns the default smooth [`MotionPolicy`] supplied when `pawsh.motion` is active.
#[must_use]
pub fn smooth_motion_policy() -> MotionPolicy {
    MotionPolicy::from_settings(&MotionSettings::default(), false)
}

/// Transient interactive state driving the Live Preview Sandbox inside the `Motion` tab.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MotionPreviewState {
    pub toggle_on: bool,
    pub segment_idx: usize,
    pub replay_epoch: u64,
}

/// Plugin-private UI messages dispatched via [`HostAction::plugin_message`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MotionMessage {
    ApplyPreset(MotionPreset),
    ResetDefaults,
    SetReducedMotionMode(ReducedMotionMode),
    SetDurationScale(f32),
    SetMaxFps(Option<u16>),
    SetSpringsEnabled(bool),
    SetSmoothScrolling(bool),
    SetControlTransitions(bool),
    SetPageTransitions(bool),
    SetPageSlideMotion(bool),
    SetStaggerEnabled(bool),
    SetPanelAnimations(bool),
    SetOverlayAnimations(bool),
    SetOobeSimplified(bool),
    SetAnimatedShadows(bool),
    SetSmoothCursorBreathing(bool),
    PreviewToggleSwitch,
    PreviewSelectSegment(usize),
    PreviewReplay,
}

struct MotionSharedState {
    active: bool,
    settings: MotionSettings,
    last_non_low_end_preset: MotionPreset,
    os_reduce_motion: bool,
    preview: MotionPreviewState,
}

impl Default for MotionSharedState {
    fn default() -> Self {
        Self {
            active: false,
            settings: MotionSettings::default(),
            last_non_low_end_preset: MotionPreset::Balanced,
            os_reduce_motion: false,
            preview: MotionPreviewState::default(),
        }
    }
}

impl MotionSharedState {
    fn activate_with(&mut self, raw: Option<&toml::Value>) {
        self.settings = motion_settings_from_toml(raw);
        if self.settings.preset != MotionPreset::LowEnd {
            self.last_non_low_end_preset = self.settings.preset;
        }
        self.os_reduce_motion = detect_os_reduce_motion();
        self.active = true;
    }

    fn deactivate(&mut self) {
        self.active = false;
    }

    fn policy_for(&self, os_reduce_motion: bool) -> Option<MotionPolicy> {
        self.active
            .then(|| MotionPolicy::from_settings(&self.settings, os_reduce_motion))
    }

    fn apply_cli_flag(&mut self, flag: &str, value: Option<&str>) -> bool {
        match flag {
            "--reduce-motion" => {
                self.settings.reduced_motion_mode = ReducedMotionMode::AlwaysReduce;
                true
            }
            "--motion-preset" => {
                if let Some(raw) = value
                    && let Some(preset) = MotionPreset::from_slug(raw)
                {
                    if preset != MotionPreset::LowEnd {
                        self.last_non_low_end_preset = preset;
                    }
                    self.settings.apply_preset(preset);
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    fn apply_message(&mut self, msg: MotionMessage) -> (bool, bool) {
        let mut persist = false;
        let mut appearance_changed = false;

        match msg {
            MotionMessage::ApplyPreset(preset) => {
                if preset != MotionPreset::LowEnd {
                    self.last_non_low_end_preset = preset;
                }
                self.settings.apply_preset(preset);
                self.preview.replay_epoch = self.preview.replay_epoch.saturating_add(1);
                persist = true;
                appearance_changed = true;
            }
            MotionMessage::ResetDefaults => {
                self.settings = MotionSettings::default();
                self.last_non_low_end_preset = MotionPreset::Balanced;
                self.preview.replay_epoch = self.preview.replay_epoch.saturating_add(1);
                persist = true;
                appearance_changed = true;
            }
            MotionMessage::SetReducedMotionMode(mode) => {
                if self.settings.reduced_motion_mode != mode {
                    self.settings.reduced_motion_mode = mode;
                    persist = true;
                    appearance_changed = true;
                }
            }
            MotionMessage::SetDurationScale(scale) => {
                let mut next = self.settings.clone();
                if next.preset == MotionPreset::Off {
                    next.preset = MotionPreset::Balanced;
                }
                next.duration_scale = scale;
                let clamped = next.clamped();
                if (self.settings.duration_scale - clamped.duration_scale).abs() > 1e-3
                    || self.settings.preset != clamped.preset
                {
                    self.settings = clamped;
                    persist = true;
                    appearance_changed = true;
                }
            }
            MotionMessage::SetMaxFps(cap) => {
                let mut next = self.settings.clone();
                next.max_fps = cap;
                let clamped = next.clamped();
                if self.settings.max_fps != clamped.max_fps {
                    self.settings = clamped;
                    persist = true;
                    appearance_changed = true;
                }
            }
            MotionMessage::SetSpringsEnabled(v) => {
                self.settings.springs_enabled = v;
                persist = true;
                appearance_changed = true;
            }
            MotionMessage::SetSmoothScrolling(v) => {
                self.settings.smooth_scrolling = v;
                persist = true;
                appearance_changed = true;
            }
            MotionMessage::SetControlTransitions(v) => {
                self.settings.control_transitions = v;
                persist = true;
                appearance_changed = true;
            }
            MotionMessage::SetPageTransitions(v) => {
                self.settings.page_transitions = v;
                persist = true;
                appearance_changed = true;
            }
            MotionMessage::SetPageSlideMotion(v) => {
                self.settings.page_slide_motion = v;
                persist = true;
                appearance_changed = true;
            }
            MotionMessage::SetStaggerEnabled(v) => {
                self.settings.stagger_enabled = v;
                persist = true;
                appearance_changed = true;
            }
            MotionMessage::SetPanelAnimations(v) => {
                self.settings.panel_animations = v;
                persist = true;
                appearance_changed = true;
            }
            MotionMessage::SetOverlayAnimations(v) => {
                self.settings.overlay_animations = v;
                persist = true;
                appearance_changed = true;
            }
            MotionMessage::SetOobeSimplified(v) => {
                self.settings.oobe_simplified = v;
                persist = true;
                appearance_changed = true;
            }
            MotionMessage::SetAnimatedShadows(v) => {
                self.settings.animated_shadows = v;
                persist = true;
                appearance_changed = true;
            }
            MotionMessage::SetSmoothCursorBreathing(v) => {
                self.settings.smooth_cursor_breathing = v;
                persist = true;
                appearance_changed = true;
            }
            MotionMessage::PreviewToggleSwitch => {
                self.preview.toggle_on = !self.preview.toggle_on;
            }
            MotionMessage::PreviewSelectSegment(idx) => {
                self.preview.segment_idx = idx.min(2);
            }
            MotionMessage::PreviewReplay => {
                self.preview.replay_epoch = self.preview.replay_epoch.saturating_add(1);
            }
        }

        (persist, appearance_changed)
    }
}

fn plugin_capabilities() -> PluginCapabilities {
    PluginCapabilities::MOTION_EFFECTS
        | PluginCapabilities::SETTINGS_UI
        | PluginCapabilities::COMMANDS
        | PluginCapabilities::CONFIG_STORAGE
        | PluginCapabilities::CLI_FLAGS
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

/// Zero-UI lifecycle plugin owning manifest, CLI flags, commands, and persisted config for `pawsh.motion`.
pub struct MotionPlugin {
    shared: Arc<RwLock<MotionSharedState>>,
}

impl PawshPlugin for MotionPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Smooth Motion",
            version: env!("CARGO_PKG_VERSION"),
            description: "GPU-frame-paced animations, spring physics, and low-end PC performance presets.",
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
            "--reduce-motion",
            false,
            "Force reduced motion (instant 0ms transitions) for this session",
        )?;
        ctx.register_cli_flag(
            "--motion-preset",
            true,
            "Override animation preset (ultra | balanced | low_end | minimal | off)",
        )?;
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        if let Ok(mut guard) = self.shared.write() {
            guard.activate_with(ctx.raw_config());
        }
        ctx.register_command(
            CommandSpec::new(CMD_CYCLE_PRESET, PLUGIN_ID, "Cycle Motion Preset")
                .with_description(
                    "Cycle animation performance preset (Ultra -> Balanced -> Low-End -> Minimal -> Off)",
                )
                .with_category("Appearance")
                .with_icon(IconName::Spline.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_TOGGLE_LOW_END,
                PLUGIN_ID,
                "Toggle Low-End PC Motion Mode",
            )
            .with_description(
                "Quickly switch between Low-End PC (30 FPS fade-only) and your previous preset",
            )
            .with_category("Appearance")
            .with_icon(IconName::Spline.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_TOGGLE_SMOOTH_SCROLLING,
                PLUGIN_ID,
                "Toggle Smooth Scrolling",
            )
            .with_description(
                "Switch between smooth spring scrolling and instant step scrolling across the app",
            )
            .with_category("Appearance")
            .with_icon(IconName::Spline.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_TOGGLE_REDUCE_MOTION, PLUGIN_ID, "Toggle Reduce Motion")
                .with_description("Switch between smooth animations and instant 0ms transitions")
                .with_category("Appearance")
                .with_icon(IconName::Spline.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_TOGGLE_CURSOR_BREATHING,
                PLUGIN_ID,
                "Toggle Breathing Cursor",
            )
            .with_description("Switch between smooth sine-breathing cursor and binary blink")
            .with_category("Appearance")
            .with_icon(IconName::Spline.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_OPEN_SETTINGS, PLUGIN_ID, "Open Motion Settings")
                .with_description(
                    "Open Preferences directly to the Motion & Low-End PC Performance tab",
                )
                .with_category("Appearance")
                .with_icon(IconName::Spline.asset_path()),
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
            guard.settings = motion_settings_from_toml(Some(config));
            if guard.settings.preset != MotionPreset::LowEnd {
                guard.last_non_low_end_preset = guard.settings.preset;
            }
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

/// GPUI 0.3 UI companion plugin providing [`MotionPolicy`], the `Motion` Settings tab,
/// live preview sandbox, CLI override support, and motion commands.
pub struct MotionUiPlugin {
    shared: Arc<RwLock<MotionSharedState>>,
}

impl MotionUiPlugin {
    fn save_config_action(settings: &MotionSettings) -> HostAction {
        HostAction::SavePluginConfig {
            plugin_id: PluginId::from(PLUGIN_ID),
            config: motion_settings_to_toml(settings),
        }
    }
}

impl UiPlugin for MotionUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        plugin_capabilities()
    }

    fn priority(&self) -> i32 {
        35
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
        vec![HostAction::NotifyAppearanceChanged]
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        if let Ok(mut guard) = self.shared.write() {
            guard.deactivate();
        }
        vec![HostAction::NotifyAppearanceChanged]
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_MOTION.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: i18n::MotionKey::TabTitle.key().to_string(),
            icon_path: Some(IconName::Spline.asset_path().to_string()),
            priority: 35,
        }]
    }

    fn settings_tab_description(
        &self,
        tab_id: &str,
        _view: &WorkspaceRenderView<'_>,
    ) -> Option<String> {
        (tab_id == TAB_MOTION).then(|| i18n::MotionKey::PluginDesc.key().to_string())
    }

    fn settings_sub_sections(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Vec<SettingsSubSectionDescriptor> {
        if tab_id != TAB_MOTION {
            return Vec::new();
        }
        let Ok(guard) = self.shared.read() else {
            return Vec::new();
        };
        let settings = guard.settings.clone();
        let os_reduce_motion = guard.os_reduce_motion;
        drop(guard);
        let effective_policy = resolve_settings_tab_policy(
            &settings,
            os_reduce_motion,
            view.motion,
            view.reduce_motion,
        );
        settings_tab::build_sub_sections(&settings, effective_policy, view.i18n.as_ref())
    }

    fn render_settings_overview_header(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        _sink: &pawsh_ui::HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_MOTION {
            return None;
        }
        let guard = self.shared.read().ok()?;
        let settings = guard.settings.clone();
        let os_reduce_motion = guard.os_reduce_motion;
        drop(guard);
        let effective_policy = resolve_settings_tab_policy(
            &settings,
            os_reduce_motion,
            view.motion,
            view.reduce_motion,
        );
        Some(settings_tab::render_motion_overview_header(
            &settings,
            effective_policy,
            os_reduce_motion,
            view.i18n.as_ref(),
            view.theme.as_ref(),
        ))
    }

    fn render_settings_sub_section(
        &self,
        tab_id: &str,
        sub_section_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &pawsh_ui::HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_MOTION {
            return None;
        }
        let guard = self.shared.read().ok()?;
        let settings = guard.settings.clone();
        let preview = guard.preview.clone();
        let os_reduce_motion = guard.os_reduce_motion;
        drop(guard);
        let effective_policy = resolve_settings_tab_policy(
            &settings,
            os_reduce_motion,
            view.motion,
            view.reduce_motion,
        );
        Some(settings_tab::render_motion_sub_section(
            sub_section_id,
            &settings,
            &preview,
            effective_policy,
            os_reduce_motion,
            view.i18n.as_ref(),
            view.theme.as_ref(),
            sink,
        ))
    }

    fn clear_settings_input_focus(&mut self) {}

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        use i18n::MotionKey as K;
        vec![
            SettingsSearchItem::new(TAB_MOTION, K::SectionPresets.key())
                .with_anchor(settings_tab::SUB_PRESETS)
                .with_keywords([
                    K::PresetUltraName.key(),
                    K::PresetUltraDesc.key(),
                    K::PresetBalancedName.key(),
                    K::PresetBalancedDesc.key(),
                    K::PresetLowEndName.key(),
                    K::PresetLowEndDesc.key(),
                    K::PresetMinimalName.key(),
                    K::PresetMinimalDesc.key(),
                    K::PresetOffName.key(),
                    K::PresetOffDesc.key(),
                    "animation",
                    "performance",
                ]),
            SettingsSearchItem::new(TAB_MOTION, K::SectionSystem.key())
                .with_anchor(settings_tab::SUB_PACING)
                .with_keywords([
                    K::BadgeOsReduced.key(),
                    K::BadgeNativeHz.key(),
                    K::ActionIgnoreOs.key(),
                    "fps",
                    "reduced motion",
                    "frame rate",
                    "60",
                    "120",
                ]),
            SettingsSearchItem::new(TAB_MOTION, K::SectionEffectsCore.key())
                .with_anchor(settings_tab::SUB_EFFECTS)
                .with_section(K::SectionEffects.key())
                .with_keywords([
                    K::ToggleSpringsTitle.key(),
                    K::ToggleSmoothScrollTitle.key(),
                    K::ToggleControlsTitle.key(),
                    "spring",
                    "smooth scroll",
                ]),
            SettingsSearchItem::new(TAB_MOTION, K::SectionEffectsTransitions.key())
                .with_anchor(settings_tab::SUB_EFFECTS)
                .with_section(K::SectionEffects.key())
                .with_keywords([
                    K::TogglePagesTitle.key(),
                    K::ToggleSlidesTitle.key(),
                    K::ToggleStaggerTitle.key(),
                    K::TogglePanelsTitle.key(),
                    K::ToggleOverlaysTitle.key(),
                    K::ToggleOobeTitle.key(),
                ]),
            SettingsSearchItem::new(TAB_MOTION, K::SectionEffectsRendering.key())
                .with_anchor(settings_tab::SUB_EFFECTS)
                .with_section(K::SectionEffects.key())
                .with_keywords([K::ToggleShadowsTitle.key(), K::ToggleCursorTitle.key()]),
            SettingsSearchItem::new(TAB_MOTION, K::SectionSandbox.key())
                .with_anchor(settings_tab::SUB_PRESETS)
                .with_keyword(K::ActionReplay.key()),
        ]
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &pawsh_ui::HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_MOTION {
            return None;
        }
        let guard = self.shared.read().ok()?;
        let settings = guard.settings.clone();
        let preview = guard.preview.clone();
        let os_reduce_motion = guard.os_reduce_motion;
        drop(guard);

        let effective_policy = resolve_settings_tab_policy(
            &settings,
            os_reduce_motion,
            view.motion,
            view.reduce_motion,
        );
        Some(settings_tab::render_motion_tab(
            &settings,
            &preview,
            effective_policy,
            os_reduce_motion,
            view.i18n.as_ref(),
            view.theme.as_ref(),
            sink,
        ))
    }

    fn provide_motion_policy(&self) -> Option<MotionPolicy> {
        self.shared
            .read()
            .ok()
            .and_then(|g| g.policy_for(g.os_reduce_motion))
    }

    fn provide_motion_policy_for(&self, os_reduce_motion: bool) -> Option<MotionPolicy> {
        if let Ok(mut guard) = self.shared.write() {
            guard.os_reduce_motion = os_reduce_motion;
            return guard.policy_for(os_reduce_motion);
        }
        self.shared
            .read()
            .ok()
            .and_then(|g| g.policy_for(os_reduce_motion))
    }

    fn subscribed_events(&self) -> HookFlags {
        // `HostEvent::CliFlag` maps to `None` in `ui_event_hook_flag` and is always delivered.
        HookFlags::empty()
    }

    fn wants_input(&self, _view: &WorkspaceRenderView<'_>) -> bool {
        false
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
        if command_id.as_str() == CMD_OPEN_SETTINGS {
            return vec![
                HostAction::ClosePopover,
                HostAction::OpenSettingsTab(TAB_MOTION.to_string()),
            ];
        }

        let Ok(mut guard) = self.shared.write() else {
            return Vec::new();
        };

        match command_id.as_str() {
            CMD_CYCLE_PRESET => {
                let next = guard.settings.preset.next();
                if next != MotionPreset::LowEnd {
                    guard.last_non_low_end_preset = next;
                }
                guard.settings.apply_preset(next);
                vec![
                    Self::save_config_action(&guard.settings),
                    HostAction::NotifyAppearanceChanged,
                ]
            }
            CMD_TOGGLE_LOW_END => {
                if guard.settings.matched_preset() == Some(MotionPreset::LowEnd) {
                    let restore = if guard.last_non_low_end_preset == MotionPreset::LowEnd {
                        MotionPreset::Balanced
                    } else {
                        guard.last_non_low_end_preset
                    };
                    guard.settings.apply_preset(restore);
                } else {
                    if guard.settings.preset != MotionPreset::LowEnd {
                        guard.last_non_low_end_preset = guard.settings.preset;
                    }
                    guard.settings.apply_preset(MotionPreset::LowEnd);
                }
                vec![
                    Self::save_config_action(&guard.settings),
                    HostAction::NotifyAppearanceChanged,
                ]
            }
            CMD_TOGGLE_SMOOTH_SCROLLING => {
                guard.settings.smooth_scrolling = !guard.settings.smooth_scrolling;
                vec![
                    Self::save_config_action(&guard.settings),
                    HostAction::NotifyAppearanceChanged,
                ]
            }
            CMD_TOGGLE_REDUCE_MOTION => {
                let next_mode =
                    if guard.settings.reduced_motion_mode == ReducedMotionMode::AlwaysReduce {
                        ReducedMotionMode::FollowSystem
                    } else {
                        ReducedMotionMode::AlwaysReduce
                    };
                guard.settings.reduced_motion_mode = next_mode;
                vec![
                    Self::save_config_action(&guard.settings),
                    HostAction::NotifyAppearanceChanged,
                ]
            }
            CMD_TOGGLE_CURSOR_BREATHING => {
                guard.settings.smooth_cursor_breathing = !guard.settings.smooth_cursor_breathing;
                vec![
                    Self::save_config_action(&guard.settings),
                    HostAction::NotifyAppearanceChanged,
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
        let Ok(action) = msg.downcast::<MotionMessage>() else {
            return Vec::new();
        };
        let Ok(mut guard) = self.shared.write() else {
            return Vec::new();
        };
        let (persist, appearance_changed) = guard.apply_message(*action);
        let mut actions = Vec::new();
        if persist {
            actions.push(Self::save_config_action(&guard.settings));
        }
        if appearance_changed {
            actions.push(HostAction::NotifyAppearanceChanged);
        } else {
            actions.push(HostAction::NotifyPluginUi);
        }
        actions
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_plugin_api::PluginHost;
    use pawsh_ui::AnimatedPresence;
    use std::path::PathBuf;

    #[test]
    fn presets_and_provide_motion_policy_for_honor_os_reduce_motion() {
        let (domain, ui) = create_plugin();
        let mut host = PluginHost::new();
        let id = host.register(domain).unwrap();

        // Inactive initially -> None (Core uses MotionPolicy::instant()).
        assert!(ui.provide_motion_policy().is_none());
        assert!(ui.provide_motion_policy_for(false).is_none());

        host.activate_configured(
            &pawsh_plugin_api::PluginsConfig::default(),
            &PathBuf::from("/tmp"),
        );
        assert!(host.is_active(&id));

        // Normal OS -> Balanced preset enabled with springs.
        let p_normal = ui.provide_motion_policy_for(false).expect("active policy");
        assert!(p_normal.enabled);
        assert!(p_normal.allows_springs());
        assert!(!p_normal.effective_reduced_motion());

        // OS reduce_motion == true with default FollowSystem -> instant policy.
        let p_os_reduced = ui.provide_motion_policy_for(true).expect("active policy");
        assert!(!p_os_reduced.enabled);
        assert!(p_os_reduced.effective_reduced_motion());

        // Switch to IgnoreSystem -> animations stay active even when OS reports reduced motion.
        let mut ignore = MotionSettings::from_preset(MotionPreset::LowEnd);
        ignore.reduced_motion_mode = ReducedMotionMode::IgnoreSystem;
        host.notify_config_changed(&id, &motion_settings_to_toml(&ignore));

        let p_low = ui.provide_motion_policy_for(true).expect("low-end policy");
        assert!(p_low.enabled);
        assert_eq!(p_low.max_fps(), Some(30.0));
        assert!(!p_low.allows_springs());
        assert!(!p_low.should_animate_oobe_slide());
        assert!(!p_low.allows_smooth_cursor());
    }

    #[test]
    fn legacy_v1_reduce_motion_config_migrates_seamlessly() {
        let legacy: toml::Value = toml::from_str(
            r"
reduce_motion = true
smooth_cursor_breathing = false
",
        )
        .unwrap();

        let parsed = motion_settings_from_toml(Some(&legacy));
        assert_eq!(parsed.reduced_motion_mode, ReducedMotionMode::AlwaysReduce);
        assert!(!parsed.smooth_cursor_breathing);
        let policy = MotionPolicy::from_settings(&parsed, false);
        assert!(!policy.enabled);
        assert!(policy.effective_reduced_motion());

        let legacy_binary: toml::Value = toml::from_str(
            r"
reduce_motion = false
smooth_cursor_breathing = false
",
        )
        .unwrap();
        let parsed_bin = motion_settings_from_toml(Some(&legacy_binary));
        let bin_policy = MotionPolicy::from_settings(&parsed_bin, false);
        assert!(bin_policy.enabled);
        assert!(!bin_policy.allows_smooth_cursor());
        assert_eq!(bin_policy.cursor_tick_interval, CURSOR_BINARY_TICK);
    }

    #[test]
    fn cli_flags_register_and_apply_preset_and_reduce_motion_overrides() {
        let (domain, _ui) = create_plugin();
        let mut host = PluginHost::new();
        let _ = host.register(domain).unwrap();

        // Registered CLI flags at init()
        let flags: Vec<&str> = host.cli_flags().iter().map(|f| f.flag).collect();
        assert!(flags.contains(&"--reduce-motion"));
        assert!(flags.contains(&"--motion-preset"));

        // Direct domain plugin `on_host_event` handling for CLI flags.
        let (mut domain2, ui2) = create_plugin();
        {
            let shared_state = &mut MotionSharedState::default();
            shared_state.activate_with(None);
            assert!(shared_state.apply_cli_flag("--motion-preset", Some("low-end")));
            assert_eq!(shared_state.settings.preset, MotionPreset::LowEnd);
            assert_eq!(shared_state.settings.max_fps, Some(30));
            assert!(shared_state.apply_cli_flag("--reduce-motion", None));
            assert_eq!(
                shared_state.settings.reduced_motion_mode,
                ReducedMotionMode::AlwaysReduce
            );
            assert!(!shared_state.apply_cli_flag("--unknown-flag", Some("x")));
        }
        let emitted = domain2.on_host_event(&HostEvent::CliFlag {
            flag: "--motion-preset".to_string(),
            value: Some("minimal".to_string()),
        });
        assert!(
            emitted
                .iter()
                .any(|a| matches!(a, HostAction::NotifyAppearanceChanged))
        );
        let _ = ui2;
    }

    #[test]
    fn lifecycle_commands_and_settings_tab_metadata() {
        let (domain, ui) = create_plugin();
        let mut host = PluginHost::new();
        let id = host.register(domain).unwrap();

        let tabs = ui.settings_tabs();
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].id, TAB_MOTION);
        assert_eq!(tabs[0].label, i18n::MotionKey::TabTitle.key());
        assert_eq!(tabs[0].priority, 35);
        assert_eq!(tabs[0].owner, id);
        assert_eq!(
            tabs[0].icon_path.as_deref(),
            Some(IconName::Spline.asset_path())
        );
        assert_eq!(ui.subscribed_events(), HookFlags::empty());

        host.activate_configured(
            &pawsh_plugin_api::PluginsConfig::default(),
            &PathBuf::from("/tmp"),
        );
        for cmd in [
            CMD_CYCLE_PRESET,
            CMD_TOGGLE_LOW_END,
            CMD_TOGGLE_SMOOTH_SCROLLING,
            CMD_TOGGLE_REDUCE_MOTION,
            CMD_TOGGLE_CURSOR_BREATHING,
            CMD_OPEN_SETTINGS,
        ] {
            assert!(
                host.commands().get(&CommandId::from(cmd)).is_some(),
                "missing expected command {cmd}"
            );
        }

        // Deactivate purges commands and drops motion policy back to None.
        host.deactivate_plugin(&id).unwrap();
        assert!(!host.is_active(&id));
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_CYCLE_PRESET))
                .is_none()
        );
        assert!(ui.provide_motion_policy_for(false).is_none());
    }

    #[test]
    fn shared_state_messages_update_settings_and_preview_cleanly() {
        let mut state = MotionSharedState::default();
        state.activate_with(None);

        let (persist, changed) =
            state.apply_message(MotionMessage::ApplyPreset(MotionPreset::LowEnd));
        assert!(persist && changed);
        assert_eq!(state.settings.matched_preset(), Some(MotionPreset::LowEnd));
        assert_eq!(state.settings.max_fps, Some(30));

        let (persist, changed) = state.apply_message(MotionMessage::SetDurationScale(1.25));
        assert!(persist && changed);
        assert_eq!(state.settings.matched_preset(), None); // Custom override

        let (persist, changed) = state.apply_message(MotionMessage::SetSmoothScrolling(true));
        assert!(persist && changed);
        assert!(state.settings.smooth_scrolling);

        let (persist, changed) = state.apply_message(MotionMessage::PreviewToggleSwitch);
        assert!(!persist && !changed);
        assert!(state.preview.toggle_on);

        let (persist, changed) = state.apply_message(MotionMessage::PreviewSelectSegment(2));
        assert!(!persist && !changed);
        assert_eq!(state.preview.segment_idx, 2);

        let prev_epoch = state.preview.replay_epoch;
        let (persist, changed) = state.apply_message(MotionMessage::PreviewReplay);
        assert!(!persist && !changed);
        assert_eq!(state.preview.replay_epoch, prev_epoch + 1);

        let (persist, changed) = state.apply_message(MotionMessage::ResetDefaults);
        assert!(persist && changed);
        assert_eq!(state.settings, MotionSettings::default());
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

        p.sync_policy(&MotionPolicy::instant());
        p.set_open(false);
        assert!(!p.is_visible());
        assert!(!p.is_animating());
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
        assert_eq!(host.i18n().t("motion.plugin.name"), "Smooth Motion");
        assert_eq!(host.i18n().t("motion.tab.title"), "Motion");
        host.i18n().set_locale(pawsh_core::Locale::ZhCn);
        assert_eq!(host.i18n().t("motion.plugin.name"), "平滑动效");
        assert_eq!(host.i18n().t("motion.tab.title"), "动效");
    }

    struct MotionTabRenderHarness {
        settings: MotionSettings,
        preview: MotionPreviewState,
        os_reduce_motion: bool,
    }

    impl gpui_kit::Render for MotionTabRenderHarness {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut gpui_kit::Context<Self>,
        ) -> impl gpui_kit::IntoElement {
            let reg = pawsh_core::I18nRegistry::new();
            reg.register_bundles(&PluginId::from(PLUGIN_ID), i18n::BUNDLES);
            let i18n_snap = reg.snapshot();
            let theme = pawsh_ui::ResolvedTheme::core_default();
            let sink = pawsh_ui::host_action_sink(|_, _, _| {});
            let policy = MotionPolicy::from_settings(&self.settings, self.os_reduce_motion);
            settings_tab::render_motion_tab(
                &self.settings,
                &self.preview,
                policy,
                self.os_reduce_motion,
                &i18n_snap,
                &theme,
                &sink,
            )
        }
    }

    #[gpui_kit::test]
    fn motion_settings_tab_renders_cleanly_across_presets_and_handles_messages(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{px, size};

        for (preset, os_reduced) in [
            (MotionPreset::Ultra, false),
            (MotionPreset::LowEnd, false),
            (MotionPreset::Balanced, true),
            (MotionPreset::Off, false),
        ] {
            let window = cx.open_window(size(px(620.0), px(900.0)), move |_, _| {
                MotionTabRenderHarness {
                    settings: MotionSettings::from_preset(preset),
                    preview: MotionPreviewState::default(),
                    os_reduce_motion: os_reduced,
                }
            });
            cx.run_until_parked();

            // Verify Off / OS-reduced states schedule zero animation frames.
            if preset == MotionPreset::Off || os_reduced {
                let frames = window
                    .update(cx, |_, window, cx| window.simulate_next_frame(cx))
                    .unwrap();
                assert_eq!(
                    frames, 0,
                    "expected 0 frames for {preset:?} / os={os_reduced}"
                );
            }
        }

        // Verify UiPlugin::handle_message emits SavePluginConfig + NotifyAppearanceChanged
        // for settings mutations and NotifyPluginUi-only for sandbox interactions.
        let (_domain, mut ui) = create_plugin();
        let window = cx.open_window(size(px(400.0), px(300.0)), |_, _| gpui_kit::Empty);
        let actions = window
            .update(cx, |_, window, cx| {
                let mut out = ui.on_activate(None, Path::new("/tmp"), window, cx);
                out.extend(ui.handle_message(
                    Box::new(MotionMessage::ApplyPreset(MotionPreset::LowEnd)),
                    window,
                    cx,
                ));
                out
            })
            .unwrap();
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyAppearanceChanged))
        );
        assert_eq!(
            ui.provide_motion_policy_for(false).unwrap().preset,
            MotionPreset::LowEnd
        );

        let preview_actions = window
            .update(cx, |_, window, cx| {
                ui.handle_message(Box::new(MotionMessage::PreviewReplay), window, cx)
            })
            .unwrap();
        assert!(
            preview_actions
                .iter()
                .all(|a| matches!(a, HostAction::NotifyPluginUi))
        );

        // Verify UiPlugin::handle_event handles CLI flags live (the path workbench uses).
        let cli_actions = window
            .update(cx, |_, window, cx| {
                ui.handle_event(
                    &HostEvent::CliFlag {
                        flag: "--motion-preset".to_string(),
                        value: Some("minimal".to_string()),
                    },
                    window,
                    cx,
                )
            })
            .unwrap();
        assert!(
            cli_actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyAppearanceChanged))
        );
        assert_eq!(
            ui.provide_motion_policy_for(false).unwrap().preset,
            MotionPreset::Minimal
        );

        let reduce_cli = window
            .update(cx, |_, window, cx| {
                ui.handle_event(
                    &HostEvent::CliFlag {
                        flag: "--reduce-motion".to_string(),
                        value: None,
                    },
                    window,
                    cx,
                )
            })
            .unwrap();
        assert!(
            reduce_cli
                .iter()
                .any(|a| matches!(a, HostAction::NotifyAppearanceChanged))
        );
        assert!(!ui.provide_motion_policy_for(false).unwrap().enabled);
    }

    #[test]
    fn settings_tab_policy_honors_core_reduce_motion_override() {
        let ultra = MotionSettings::from_preset(MotionPreset::Ultra);

        // Normal host motion -> resolves from plugin settings.
        let active_host = MotionPolicy::ultra();
        let resolved = resolve_settings_tab_policy(&ultra, false, &active_host, false);
        assert!(resolved.enabled);
        assert!(resolved.allows_springs());

        // Core `[ui].reduce_motion = Some(true)` forces host `MotionPolicy::instant()` + `view.reduce_motion = true`
        // even when plugin settings are `Ultra` and `os_reduce_motion == false` (or `IgnoreSystem`).
        let mut ignore_os = ultra;
        ignore_os.reduced_motion_mode = ReducedMotionMode::IgnoreSystem;
        let instant_host = MotionPolicy::instant();
        let overridden = resolve_settings_tab_policy(&ignore_os, false, &instant_host, true);
        assert!(!overridden.enabled);
        assert!(overridden.effective_reduced_motion());
    }

    #[gpui_kit::test]
    fn zh_cn_motion_tab_and_equal_height_preset_cards_render_cleanly(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{
            AppContext as _, Bounds, IntoElement, ParentElement, Pixels, Styled, canvas, div, px,
            size,
        };
        use pawsh_ui::components::{CardRow, SelectableCard};
        use std::cell::RefCell;
        use std::rc::Rc;

        // 1. Render full Motion tab in zh-CN at narrow 520px content width across presets.
        struct ZhMotionHarness {
            settings: MotionSettings,
        }
        impl gpui_kit::Render for ZhMotionHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut gpui_kit::Context<Self>,
            ) -> impl IntoElement {
                let reg = pawsh_core::I18nRegistry::new();
                reg.register_bundles(&PluginId::from(PLUGIN_ID), i18n::BUNDLES);
                reg.set_locale(pawsh_core::Locale::ZhCn);
                let i18n_snap = reg.snapshot();
                let theme = pawsh_ui::ResolvedTheme::core_default();
                let sink = pawsh_ui::host_action_sink(|_, _, _| {});
                let policy = MotionPolicy::from_settings(&self.settings, false);
                settings_tab::render_motion_tab(
                    &self.settings,
                    &MotionPreviewState::default(),
                    policy,
                    false,
                    &i18n_snap,
                    &theme,
                    &sink,
                )
            }
        }

        // 2. Verify CardRow + SelectableCard::fill_height(true) produces exact equal card body
        //    heights AND identical description top baselines when a 1-line middle card ("均衡")
        //    sits beside 2-line siblings ("极致", "低配优化").
        struct PresetHeightProbeView {
            heights: Rc<RefCell<[f32; 3]>>,
            desc_ys: Rc<RefCell<[f32; 3]>>,
        }
        impl gpui_kit::Render for PresetHeightProbeView {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut gpui_kit::Context<Self>,
            ) -> impl IntoElement {
                let theme = pawsh_ui::ResolvedTheme::core_default();
                let ct = &theme.components;
                let desc_heights = [31.0_f32, 15.5_f32, 31.0_f32];
                let mut row = CardRow::new().gap(8.0);
                for (idx, dh) in desc_heights.into_iter().enumerate() {
                    let heights = Rc::clone(&self.heights);
                    let desc_ys = Rc::clone(&self.desc_ys);
                    row = row.child(
                        SelectableCard::new(("probe-preset", idx), idx == 1, ct)
                            .padding(11.0)
                            .min_height(78.0)
                            .fill_height(true)
                            .compact_check(true)
                            .motion(MotionPolicy::instant())
                            .child(
                                div()
                                    .relative()
                                    .flex_1()
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .child(div().h(px(18.0)))
                                    .child(
                                        div().relative().h(px(dh)).child(
                                            canvas(
                                                move |bounds: Bounds<Pixels>, _, _| {
                                                    desc_ys.borrow_mut()[idx] =
                                                        f32::from(bounds.origin.y);
                                                },
                                                |_, (), _, _| {},
                                            )
                                            .absolute()
                                            .inset_0(),
                                        ),
                                    )
                                    .child(
                                        canvas(
                                            move |bounds: Bounds<Pixels>, _, _| {
                                                heights.borrow_mut()[idx] =
                                                    f32::from(bounds.size.height);
                                            },
                                            |_, (), _, _| {},
                                        )
                                        .absolute()
                                        .inset_0(),
                                    ),
                            ),
                    );
                }
                div().w(px(520.0)).p(px(12.0)).child(row)
            }
        }

        let mut custom = MotionSettings::from_preset(MotionPreset::Balanced);
        custom.page_transitions = false;
        let _zh_win = cx.open_window(size(px(520.0), px(900.0)), move |_, _| ZhMotionHarness {
            settings: custom,
        });
        cx.run_until_parked();

        let heights = Rc::new(RefCell::new([0.0_f32; 3]));
        let heights_ref = Rc::clone(&heights);
        let desc_ys = Rc::new(RefCell::new([0.0_f32; 3]));
        let desc_ys_ref = Rc::clone(&desc_ys);
        let probe_win = cx.open_window(size(px(560.0), px(300.0)), move |_, _| {
            PresetHeightProbeView {
                heights: heights_ref,
                desc_ys: desc_ys_ref,
            }
        });
        cx.run_until_parked();
        cx.update_window(probe_win.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        let h = *heights.borrow();
        let dy = *desc_ys.borrow();
        assert!(
            h[0] > 50.0,
            "expected realistic inner card height, got {h:?}"
        );
        assert!(
            (h[0] - h[1]).abs() < 0.5 && (h[1] - h[2]).abs() < 0.5,
            "1-line middle preset card must match 2-line sibling heights: {h:?}"
        );
        assert!(
            (dy[0] - dy[1]).abs() < 0.5 && (dy[1] - dy[2]).abs() < 0.5,
            "description top baselines must align across 1-line and 2-line cards: {dy:?}"
        );
    }

    #[test]
    fn motion_sub_menus_overview_and_search_anchors() {
        let (_domain, ui) = create_plugin();
        let theme = pawsh_ui::ResolvedTheme::core_default();
        let motion = MotionPolicy::instant();
        let i18n_reg = pawsh_core::I18nRegistry::with_core_bundles(pawsh_core::Locale::En);
        i18n_reg.register_bundles(&PluginId::from(PLUGIN_ID), i18n::BUNDLES);
        let i18n = i18n_reg.snapshot();
        let term_settings = pawsh_ui::TerminalSettings::default();
        let commands = pawsh_plugin_api::CommandRegistry::new();
        let services = pawsh_plugin_api::ServiceRegistry::new();
        let sink = pawsh_ui::host_action_sink(|_, _, _| {});

        let view = WorkspaceRenderView {
            window_id: pawsh_core::WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: pawsh_core::ThemeTone::Dark,
            system_accent: None,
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
            viewport_size: gpui_kit::size(gpui_kit::px(1024.0), gpui_kit::px(720.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: true,
            active_settings_tab: Some(TAB_MOTION),
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };

        assert!(ui.settings_tab_description(TAB_MOTION, &view).is_some());
        let subs = ui.settings_sub_sections(TAB_MOTION, &view);
        let ids: Vec<&str> = subs.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["presets", "pacing", "effects"]);
        assert!(
            ui.render_settings_overview_header(TAB_MOTION, &view, &sink)
                .is_some()
        );
        assert!(ui.render_settings_tab(TAB_MOTION, &view, &sink).is_some());
        for sub_id in &ids {
            assert!(
                ui.render_settings_sub_section(TAB_MOTION, sub_id, &view, &sink)
                    .is_some()
            );
        }
        for item in ui.settings_search_items(&view) {
            let anchor = item.anchor_id.as_deref().expect("search anchor set");
            assert!(ids.contains(&anchor), "unexpected anchor {anchor}");
        }
        assert!(!ui.wants_input(&view));
    }
}
