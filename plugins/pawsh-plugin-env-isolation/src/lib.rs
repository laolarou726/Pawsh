//! Visual Environment Isolation plugin (`pawsh.env_isolation`) for Pawsh.
//!
//! Resolves [`EnvironmentVisualStyle`] (window top-bar tint, highlighted border, subtle terminal
//! watermark, tab accent, and command-broadcast confirmation guard) from explicit
//! `SessionTarget.env_tag` or customizable hostname/label glob rules, and renders per-pane
//! borders & corner badges so Prod vs Staging vs Dev panes stay unmistakable.

pub mod i18n;
pub mod overlay;
pub mod rules;

mod settings_tab;

pub use rules::{
    COLOR_SWATCHES, DangerousCommandGuardConfig, DangerousCommandRule, EditField, EnvColorSwatch,
    EnvIsolationConfig, EnvIsolationMessage, EnvIsolationState, EnvironmentRule, RuleEditorState,
    SessionEnvTracker, extract_target_candidates, extract_target_candidates_tiered,
    is_negated_prod_candidate, match_command_regex, match_command_substring, match_pattern,
    parse_csv_list, target_explicitly_disabled,
};

use gpui_kit::{AnyElement, App, Keystroke, Window};
use parking_lot::RwLock;
use pawsh_core::{EnvironmentVisualStyle, PluginId, SessionId, SessionTarget};
use pawsh_plugin_api::{
    CommandExecutionContext, CommandId, CommandInterceptDecision, CommandSpec,
    EnvironmentStylePolicy, GuardSeverity, HookFlags, HostAction, HostEvent, PawshPlugin,
    PluginActions, PluginActivateContext, PluginCapabilities, PluginCategory,
    PluginDeactivateContext, PluginInitContext, PluginManifest, PluginResult, SettingsSearchItem,
    SettingsSubSectionDescriptor, SettingsTabDescriptor,
};
use pawsh_ui::components::TextEditOutcome;
use pawsh_ui::{
    FormKeyDispatch, HostActionSink, IconName, PaneOverlayContext, UiPlugin, WorkspaceRenderView,
    is_escape_key,
};
use std::any::Any;
use std::path::Path;
use std::sync::Arc;

pub const PLUGIN_ID: &str = "pawsh.env_isolation";
const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);
const RULE_EDIT_FIELDS: [EditField; 4] = [
    EditField::Name,
    EditField::BadgeLabel,
    EditField::TagAliases,
    EditField::HostPatterns,
];
pub const TAB_ENV_ISOLATION: &str = "env_isolation";
pub const CMD_TOGGLE_ISOLATION: &str = "env_isolation.toggle";
pub const CMD_TOGGLE_WATERMARK: &str = "env_isolation.toggle_watermark";
pub const CMD_OPEN_SETTINGS: &str = "env_isolation.open_settings";

const CAPABILITIES: PluginCapabilities = PluginCapabilities::ENV_ISOLATION
    .union(PluginCapabilities::PANE_OVERLAY_UI)
    .union(PluginCapabilities::SETTINGS_UI)
    .union(PluginCapabilities::COMMANDS)
    .union(PluginCapabilities::SESSION_HOOKS)
    .union(PluginCapabilities::CONFIG_STORAGE)
    .union(PluginCapabilities::SERVICES);

struct EnvIsolationPolicy(Arc<RwLock<EnvIsolationState>>);

impl EnvironmentStylePolicy for EnvIsolationPolicy {
    fn resolve_override_preset(
        &self,
        preset_id: &str,
        target: &SessionTarget,
    ) -> Option<EnvironmentVisualStyle> {
        let guard = self.0.read();
        if !guard.active {
            return None;
        }
        guard.config.resolve_override_preset(preset_id, target)
    }
}

/// Constructs the paired domain (`PawshPlugin`) and GPUI UI (`UiPlugin`) instances for
/// `pawsh.env_isolation`.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let shared = Arc::new(RwLock::new(EnvIsolationState::default()));
    (
        Box::new(EnvIsolationPlugin {
            shared: Arc::clone(&shared),
        }),
        Box::new(EnvIsolationUiPlugin { shared }),
    )
}

/// Zero-UI lifecycle plugin registering `en`/`zh-CN` translations, commands, and locale hooks.
pub struct EnvIsolationPlugin {
    shared: Arc<RwLock<EnvIsolationState>>,
}

impl PawshPlugin for EnvIsolationPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Visual Environment Isolation",
            version: env!("CARGO_PKG_VERSION"),
            description: "Custom window top-bar colors, highlighted borders, subtle watermarks, and per-pane badges for Prod, Staging, Dev, and custom environments.",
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
        self.shared.write().activate_with(ctx.raw_config());
        ctx.subscribe_hooks(
            HookFlags::ON_LOCALE_CHANGED
                | HookFlags::ON_COMMAND_INTERCEPT
                | HookFlags::ON_SESSION_OPENED
                | HookFlags::ON_SESSION_CLOSED
                | HookFlags::ON_COMMAND_BLOCK
                | HookFlags::ON_CWD_CHANGED,
        )?;
        let policy: Arc<dyn EnvironmentStylePolicy> =
            Arc::new(EnvIsolationPolicy(Arc::clone(&self.shared)));
        ctx.register_service::<Arc<dyn EnvironmentStylePolicy>>(Arc::new(policy))?;
        ctx.register_command(
            CommandSpec::new(
                CMD_TOGGLE_ISOLATION,
                PLUGIN_ID,
                "Toggle Visual Environment Isolation",
            )
            .with_description(
                "Enable or disable environment top-bar tinting, borders, and watermarks",
            )
            .with_category("Appearance")
            .with_icon(IconName::ShieldAlert.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_TOGGLE_WATERMARK,
                PLUGIN_ID,
                "Toggle Environment Watermark",
            )
            .with_description("Show or hide subtle terminal environment watermarks")
            .with_category("Appearance")
            .with_icon(IconName::Stamp.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_OPEN_SETTINGS,
                PLUGIN_ID,
                "Open Environment Isolation Settings",
            )
            .with_description(
                "Configure Prod/Staging/Dev visual isolation presets and custom host rules",
            )
            .with_category("Appearance")
            .with_icon(IconName::ShieldAlert.asset_path()),
        )?;
        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        self.shared.write().deactivate();
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        self.shared.write().config = EnvIsolationConfig::from_toml(Some(config));
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::LocaleChanged(_) => vec![HostAction::NotifyPluginUi],
            HostEvent::SessionOpened { session_id, target } => {
                self.shared.write().on_session_opened(*session_id, target);
                Vec::new()
            }
            HostEvent::SessionClosed { session_id } => {
                self.shared.write().on_session_closed(*session_id);
                Vec::new()
            }
            HostEvent::SessionRunningCommandChanged {
                session_id,
                command,
            } => {
                let changed = self
                    .shared
                    .write()
                    .on_running_command_changed(*session_id, command.as_deref());
                if changed {
                    vec![HostAction::RefreshEnvironment]
                } else {
                    Vec::new()
                }
            }
            HostEvent::SessionCwdUpdated(update) => {
                let changed = self
                    .shared
                    .write()
                    .on_cwd_updated(update.session_id, update.hostname.as_deref());
                if changed {
                    vec![HostAction::RefreshEnvironment]
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        }
    }

    fn before_command_execute(&self, ctx: &CommandExecutionContext) -> CommandInterceptDecision {
        let guard = self.shared.read();
        if !guard.active || !guard.config.enabled {
            return CommandInterceptDecision::Allow;
        }
        guard
            .config
            .command_guard
            .evaluate(ctx, &guard.config.rules)
    }
}

/// GPUI 0.3 UI companion plugin for `pawsh.env_isolation`.
pub struct EnvIsolationUiPlugin {
    shared: Arc<RwLock<EnvIsolationState>>,
}

impl EnvIsolationUiPlugin {
    fn save_and_refresh(config: &EnvIsolationConfig) -> Vec<HostAction> {
        vec![
            ACTIONS.save_config(config.to_toml()),
            HostAction::RefreshEnvironment,
            HostAction::NotifyPluginUi,
        ]
    }

    /// Pure message handler callable from GPUI `handle_message` and headless unit tests.
    pub fn process_message(&self, msg: EnvIsolationMessage) -> Vec<HostAction> {
        let mut guard = self.shared.write();
        match msg {
            EnvIsolationMessage::SetEnabled(v) => guard.config.enabled = v,
            EnvIsolationMessage::SetTitlebarTint(v) => guard.config.enable_titlebar_tint = v,
            EnvIsolationMessage::SetBorderHighlight(v) => {
                guard.config.enable_border_highlight = v;
            }
            EnvIsolationMessage::SetWatermark(v) => guard.config.enable_watermark = v,
            EnvIsolationMessage::SetWatermarkScale(scale) => {
                guard.config.watermark_opacity_scale = scale.clamp(
                    EnvIsolationConfig::MIN_WATERMARK_SCALE,
                    EnvIsolationConfig::MAX_WATERMARK_SCALE,
                );
            }
            EnvIsolationMessage::SetTabAccent(v) => guard.config.enable_tab_accent = v,
            EnvIsolationMessage::SetPaneBadge(v) => guard.config.enable_pane_badge = v,
            EnvIsolationMessage::SetDetectNestedRemote(v) => {
                guard.config.detect_nested_remote_sessions = v;
            }
            EnvIsolationMessage::SetTerminalBgTint(v) => {
                guard.config.enable_terminal_bg_tint = v;
            }
            EnvIsolationMessage::SetBgTintIntensity(scale) => {
                guard.config.bg_tint_intensity = scale.clamp(
                    EnvIsolationConfig::MIN_BG_TINT_INTENSITY,
                    EnvIsolationConfig::MAX_BG_TINT_INTENSITY,
                );
            }
            EnvIsolationMessage::SetAutoTheme(v) => {
                guard.config.enable_auto_theme = v;
            }
            EnvIsolationMessage::SetRuleThemeId { rule_id, theme_id } => {
                if let Some(rule) = guard.config.rules.iter_mut().find(|r| r.id == rule_id) {
                    rule.style.terminal_theme_id = theme_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string);
                }
            }
            EnvIsolationMessage::ToggleRuleEnabled(rule_id) => {
                if let Some(rule) = guard.config.rules.iter_mut().find(|r| r.id == rule_id) {
                    rule.enabled = !rule.enabled;
                }
            }
            EnvIsolationMessage::ToggleRuleBroadcastGuard(rule_id) => {
                if let Some(rule) = guard.config.rules.iter_mut().find(|r| r.id == rule_id) {
                    rule.style.require_broadcast_confirm = !rule.style.require_broadcast_confirm;
                }
            }
            EnvIsolationMessage::ApplyRuleSwatch { rule_id, swatch_id } => {
                if let Some(swatch) = COLOR_SWATCHES.iter().find(|s| s.id == swatch_id)
                    && let Some(rule) = guard.config.rules.iter_mut().find(|r| r.id == rule_id)
                {
                    rule.apply_swatch(*swatch);
                }
            }
            EnvIsolationMessage::StartEditRule(rule_id) => {
                guard.guard_pattern_focused = false;
                if let Some(rule) = guard.config.rules.iter().find(|r| r.id == rule_id) {
                    guard.editor = Some(RuleEditorState::from_rule(rule));
                }
                return vec![HostAction::NotifyPluginUi];
            }
            EnvIsolationMessage::FocusEditField(field) => {
                if let Some(ed) = guard.editor.as_mut() {
                    ed.focused_field = field;
                }
                return vec![HostAction::NotifyPluginUi];
            }
            EnvIsolationMessage::SetFieldSelection {
                field,
                anchor,
                cursor,
            } => {
                if let Some(ed) = guard.editor.as_mut() {
                    ed.focused_field = field;
                    ed.edit_for_mut(field).set_selection(anchor, cursor);
                }
                return vec![HostAction::NotifyPluginUi];
            }
            EnvIsolationMessage::FinishEditRule => {
                if let Some(ed) = guard.editor.take()
                    && let Some(rule) = guard.config.rules.iter_mut().find(|r| r.id == ed.rule_id)
                {
                    ed.apply_to_rule(rule);
                }
            }
            EnvIsolationMessage::AddCustomRule => {
                let seq = guard.next_custom_seq();
                let rule = EnvironmentRule::custom(seq);
                let editor = RuleEditorState::from_rule(&rule);
                guard.config.rules.push(rule);
                guard.editor = Some(editor);
            }
            EnvIsolationMessage::DeleteRule(rule_id) => {
                guard.config.rules.retain(|r| r.builtin || r.id != rule_id);
                if guard
                    .editor
                    .as_ref()
                    .is_some_and(|ed| ed.rule_id == rule_id)
                {
                    guard.editor = None;
                }
            }
            EnvIsolationMessage::ResetPresets => {
                guard.config = EnvIsolationConfig::default();
                guard.editor = None;
                guard.guard_pattern_focused = false;
            }
            EnvIsolationMessage::SetCommandGuardEnabled(enabled) => {
                guard.config.command_guard.enabled = enabled;
                if !enabled {
                    guard.guard_pattern_focused = false;
                }
            }
            EnvIsolationMessage::ToggleProtectedEnv(env_id) => {
                let envs = &mut guard.config.command_guard.protected_envs;
                if let Some(pos) = envs.iter().position(|e| e.eq_ignore_ascii_case(&env_id)) {
                    envs.remove(pos);
                } else {
                    envs.push(env_id);
                }
            }
            EnvIsolationMessage::ToggleGuardRuleEnabled(rule_id) => {
                if let Some(rule) = guard
                    .config
                    .command_guard
                    .rules
                    .iter_mut()
                    .find(|r| r.id == rule_id)
                {
                    rule.enabled = !rule.enabled;
                }
            }
            EnvIsolationMessage::DeleteGuardRule(rule_id) => {
                guard
                    .config
                    .command_guard
                    .rules
                    .retain(|r| r.builtin || r.id != rule_id);
            }
            EnvIsolationMessage::FocusGuardPatternInput => {
                guard.editor = None;
                guard.guard_pattern_focused = true;
                return vec![HostAction::NotifyPluginUi];
            }
            EnvIsolationMessage::SetGuardPatternSelection { anchor, cursor } => {
                guard.editor = None;
                guard.guard_pattern_focused = true;
                guard.guard_pattern_input.set_selection(anchor, cursor);
                return vec![HostAction::NotifyPluginUi];
            }
            EnvIsolationMessage::ToggleGuardNewIsRegex => {
                guard.guard_new_is_regex = !guard.guard_new_is_regex;
                return vec![HostAction::NotifyPluginUi];
            }
            EnvIsolationMessage::AddCustomGuardRule => {
                let pattern = guard.guard_pattern_input.text().trim().to_string();
                if pattern.is_empty() {
                    return Vec::new();
                }
                let id = guard.config.command_guard.next_custom_rule_id();
                let is_regex = guard.guard_new_is_regex;
                let desc = if is_regex {
                    format!("Custom regex pattern: {pattern}")
                } else {
                    format!("Custom command pattern: {pattern}")
                };
                guard
                    .config
                    .command_guard
                    .rules
                    .push(DangerousCommandRule::custom(
                        id,
                        pattern,
                        is_regex,
                        desc,
                        GuardSeverity::High,
                    ));
                guard.guard_pattern_input.clear();
            }
            EnvIsolationMessage::ResetGuardRules => {
                guard.config.command_guard = DangerousCommandGuardConfig::default();
                guard.guard_pattern_input.clear();
            }
        }
        guard.config = guard.config.clamped();
        Self::save_and_refresh(&guard.config)
    }

    /// Pure command handler callable without a live GPUI window.
    pub fn dispatch_command(&self, command_id: &CommandId) -> Vec<HostAction> {
        match command_id.as_str() {
            CMD_TOGGLE_ISOLATION => {
                let next = !self.shared.read().config.enabled;
                self.process_message(EnvIsolationMessage::SetEnabled(next))
            }
            CMD_TOGGLE_WATERMARK => {
                let next = !self.shared.read().config.enable_watermark;
                self.process_message(EnvIsolationMessage::SetWatermark(next))
            }
            CMD_OPEN_SETTINGS => vec![HostAction::open_settings_tab(TAB_ENV_ISOLATION)],
            _ => Vec::new(),
        }
    }

    /// Pure keyboard handler for inline rule editing and dangerous-command pattern input
    /// in the Environment Isolation settings tab.
    pub fn process_key_down(
        &self,
        keystroke: &Keystroke,
        settings_open: bool,
        active_settings_tab: Option<&str>,
    ) -> Option<Vec<HostAction>> {
        if !settings_open || active_settings_tab != Some(TAB_ENV_ISOLATION) {
            return None;
        }
        let mut guard = self.shared.write();
        if guard.guard_pattern_focused && guard.editor.is_none() {
            let key = keystroke.key.as_str();
            let mods = &keystroke.modifiers;
            if is_escape_key(keystroke) {
                guard.guard_pattern_focused = false;
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            if FormKeyDispatch::is_submit_key(keystroke) {
                let pattern = guard.guard_pattern_input.text().trim().to_string();
                if pattern.is_empty() {
                    guard.guard_pattern_focused = false;
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                let id = guard.config.command_guard.next_custom_rule_id();
                let is_regex = guard.guard_new_is_regex;
                let desc = if is_regex {
                    format!("Custom regex pattern: {pattern}")
                } else {
                    format!("Custom command pattern: {pattern}")
                };
                guard
                    .config
                    .command_guard
                    .rules
                    .push(DangerousCommandRule::custom(
                        id,
                        pattern,
                        is_regex,
                        desc,
                        GuardSeverity::High,
                    ));
                guard.guard_pattern_input.clear();
                guard.config = guard.config.clamped();
                return Some(Self::save_and_refresh(&guard.config));
            }
            if key == "backspace" {
                if mods.platform || mods.control {
                    guard.guard_pattern_input.clear();
                } else {
                    guard.guard_pattern_input.backspace();
                }
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            if key == "delete" {
                guard.guard_pattern_input.delete();
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            if mods.platform || mods.control {
                return None;
            }
            let text_to_insert: Option<&str> = if let Some(ch) = keystroke.key_char.as_deref() {
                if !ch.is_empty() && !ch.chars().all(char::is_control) {
                    Some(ch)
                } else {
                    None
                }
            } else if key == "space" {
                Some(" ")
            } else if key.chars().count() == 1 && !mods.alt {
                Some(key)
            } else {
                None
            };
            if let Some(text) = text_to_insert {
                guard.guard_pattern_input.insert_str(text);
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            return None;
        }
        guard.editor.as_ref()?;

        let key = keystroke.key.as_str();
        let mods = &keystroke.modifiers;

        if is_escape_key(keystroke) || FormKeyDispatch::is_submit_key(keystroke) {
            if let Some(ed) = guard.editor.take()
                && let Some(rule) = guard.config.rules.iter_mut().find(|r| r.id == ed.rule_id)
            {
                ed.apply_to_rule(rule);
            }
            guard.config = guard.config.clamped();
            return Some(Self::save_and_refresh(&guard.config));
        }

        if let Some(reverse) = FormKeyDispatch::tab_direction(keystroke) {
            if let Some(ed) = guard.editor.as_mut()
                && let Some(next) =
                    FormKeyDispatch::cycle_focus(&RULE_EDIT_FIELDS, Some(ed.focused_field), reverse)
            {
                ed.focused_field = next;
            }
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        if key == "left" || key == "right" || key == "home" || key == "end" {
            if !cfg!(target_os = "macos")
                && mods.alt
                && !mods.control
                && !mods.platform
                && !mods.shift
                && key == "left"
            {
                return None;
            }
            let word_mod = if cfg!(target_os = "macos") {
                mods.alt && !mods.platform && !mods.control
            } else {
                mods.control && !mods.platform && !mods.alt
            };
            if let Some(ed) = guard.editor.as_mut() {
                let edit = ed.active_edit_mut();
                match key {
                    "left" => {
                        edit.move_left(mods.shift, word_mod);
                    }
                    "right" => {
                        edit.move_right(mods.shift, word_mod);
                    }
                    "home" => {
                        edit.move_home(mods.shift);
                    }
                    _ => {
                        edit.move_end(mods.shift);
                    }
                }
            }
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        let primary = if cfg!(target_os = "macos") {
            mods.platform && !mods.control && !mods.alt
        } else {
            mods.control && !mods.platform && !mods.alt
        };
        if primary && !mods.shift && key == "a" {
            if let Some(ed) = guard.editor.as_mut() {
                ed.active_edit_mut().select_all();
            }
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        if key == "backspace" {
            if let Some(ed) = guard.editor.as_mut() {
                let edit = ed.active_edit_mut();
                if mods.platform || mods.control {
                    edit.clear();
                } else {
                    edit.backspace();
                }
            }
            // Live-apply edits so preview updates immediately
            let snapshot = guard.editor.clone();
            if let Some(ed) = snapshot
                && let Some(rule) = guard.config.rules.iter_mut().find(|r| r.id == ed.rule_id)
            {
                ed.apply_to_rule(rule);
            }
            return Some(Self::save_and_refresh(&guard.config));
        }

        if key == "delete" {
            if let Some(ed) = guard.editor.as_mut() {
                let edit = ed.active_edit_mut();
                if mods.control || mods.alt {
                    edit.delete_word_forward();
                } else {
                    edit.delete();
                }
            }
            let snapshot = guard.editor.clone();
            if let Some(ed) = snapshot
                && let Some(rule) = guard.config.rules.iter_mut().find(|r| r.id == ed.rule_id)
            {
                ed.apply_to_rule(rule);
            }
            return Some(Self::save_and_refresh(&guard.config));
        }

        if mods.platform || mods.control {
            return None;
        }

        let text_to_insert: Option<&str> = if let Some(ch) = keystroke.key_char.as_deref() {
            if !ch.is_empty() && !ch.chars().all(char::is_control) {
                Some(ch)
            } else {
                None
            }
        } else if key == "space" {
            Some(" ")
        } else if key.chars().count() == 1 && !mods.alt {
            Some(key)
        } else {
            None
        };

        if let Some(text) = text_to_insert {
            if let Some(ed) = guard.editor.as_mut() {
                ed.active_edit_mut().insert_str(text);
            }
            let snapshot = guard.editor.clone();
            if let Some(ed) = snapshot
                && let Some(rule) = guard.config.rules.iter_mut().find(|r| r.id == ed.rule_id)
            {
                ed.apply_to_rule(rule);
            }
            return Some(Self::save_and_refresh(&guard.config));
        }

        None
    }

    /// Pure paste handler for inline rule editing.
    pub fn process_paste(
        &self,
        text: &str,
        settings_open: bool,
        active_settings_tab: Option<&str>,
    ) -> Option<Vec<HostAction>> {
        if !settings_open || active_settings_tab != Some(TAB_ENV_ISOLATION) {
            return None;
        }
        let mut guard = self.shared.write();
        let cleaned = text.replace(['\r', '\n'], " ");
        if guard.guard_pattern_focused && guard.editor.is_none() {
            guard.guard_pattern_input.insert_str(&cleaned);
            return Some(vec![HostAction::NotifyPluginUi]);
        }
        let ed = guard.editor.as_mut()?;
        ed.active_edit_mut().insert_str(&cleaned);
        let snapshot = ed.clone();
        if let Some(rule) = guard
            .config
            .rules
            .iter_mut()
            .find(|r| r.id == snapshot.rule_id)
        {
            snapshot.apply_to_rule(rule);
        }
        Some(Self::save_and_refresh(&guard.config))
    }

    /// Pure text input handler for keyboard typing and IME commits.
    pub fn process_text_input(
        &self,
        text: &str,
        settings_open: bool,
        active_settings_tab: Option<&str>,
    ) -> Option<Vec<HostAction>> {
        if !settings_open || active_settings_tab != Some(TAB_ENV_ISOLATION) {
            return None;
        }
        let mut guard = self.shared.write();
        if guard.guard_pattern_focused && guard.editor.is_none() {
            if FormKeyDispatch::handle_paste(&mut guard.guard_pattern_input, text) {
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            return Some(Vec::new());
        }
        let ed = guard.editor.as_mut()?;
        if !FormKeyDispatch::handle_paste(ed.active_edit_mut(), text) {
            return Some(Vec::new());
        }
        let snapshot = ed.clone();
        if let Some(rule) = guard
            .config
            .rules
            .iter_mut()
            .find(|r| r.id == snapshot.rule_id)
        {
            snapshot.apply_to_rule(rule);
        }
        Some(Self::save_and_refresh(&guard.config))
    }
    /// Returns `(guard_pattern_mounted, rule_editor_mounted)` for the active settings view.
    fn mounted_input_state(&self, view: &WorkspaceRenderView<'_>) -> (bool, bool) {
        if view.active_overlay.is_some()
            || view.active_popover.is_some()
            || !view.settings_open
            || view.active_settings_tab != Some(TAB_ENV_ISOLATION)
        {
            return (false, false);
        }
        let guard = self.shared.read();
        match view.active_settings_sub_section {
            None => (
                guard.guard_pattern_focused && guard.editor.is_none(),
                guard.editor.is_some(),
            ),
            Some(settings_tab::SUB_ENV_GUARD) => (guard.guard_pattern_focused, false),
            Some(settings_tab::SUB_ENV_RULES) => (false, guard.editor.is_some()),
            Some(_) => (false, false),
        }
    }
}

impl UiPlugin for EnvIsolationUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        CAPABILITIES
    }

    fn priority(&self) -> i32 {
        35
    }

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::ON_LOCALE_CHANGED
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        let (guard_active, editor_active) = self.mounted_input_state(view);
        guard_active || editor_active
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        _config_root: &Path,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        let mut guard = self.shared.write();
        if !guard.active {
            guard.activate_with(config);
        }
        vec![HostAction::RefreshEnvironment]
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        self.shared.write().deactivate();
        vec![HostAction::RefreshEnvironment, HostAction::NotifyPluginUi]
    }

    fn handle_event(
        &mut self,
        event: &HostEvent,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        if matches!(event, HostEvent::LocaleChanged(_)) {
            return vec![HostAction::NotifyPluginUi];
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
        self.dispatch_command(command_id)
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(action) = msg.downcast::<EnvIsolationMessage>() else {
            return Vec::new();
        };
        self.process_message(*action)
    }

    fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        let (guard_active, editor_active) = self.mounted_input_state(view);
        if !guard_active && !editor_active {
            return None;
        }
        {
            let mut guard = self.shared.write();
            if guard_active {
                match guard
                    .guard_pattern_input
                    .handle_keystroke(keystroke, cx, false)
                {
                    TextEditOutcome::TextChanged | TextEditOutcome::SelectionChanged => {
                        return Some(vec![HostAction::NotifyPluginUi]);
                    }
                    TextEditOutcome::Ignored => {}
                }
            } else if editor_active && let Some(ed) = guard.editor.as_mut() {
                match ed.active_edit_mut().handle_keystroke(keystroke, cx, false) {
                    TextEditOutcome::TextChanged => {
                        let snapshot = ed.clone();
                        if let Some(rule) = guard
                            .config
                            .rules
                            .iter_mut()
                            .find(|r| r.id == snapshot.rule_id)
                        {
                            snapshot.apply_to_rule(rule);
                        }
                        return Some(Self::save_and_refresh(&guard.config));
                    }
                    TextEditOutcome::SelectionChanged => {
                        return Some(vec![HostAction::NotifyPluginUi]);
                    }
                    TextEditOutcome::Ignored => {}
                }
            }
        }
        self.process_key_down(keystroke, view.settings_open, view.active_settings_tab)
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        let (guard_active, editor_active) = self.mounted_input_state(view);
        if !guard_active && !editor_active {
            return None;
        }
        let guard = self.shared.read();
        if guard_active {
            return Some(FormKeyDispatch::handle_copy(
                &guard.guard_pattern_input,
                false,
            ));
        }
        let ed = guard.editor.as_ref()?;
        Some(FormKeyDispatch::handle_copy(ed.active_edit(), false))
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        let (guard_active, editor_active) = self.mounted_input_state(view);
        if !guard_active && !editor_active {
            return None;
        }
        self.process_paste(text, view.settings_open, view.active_settings_tab)
    }

    fn handle_text_input(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        let (guard_active, editor_active) = self.mounted_input_state(view);
        if !guard_active && !editor_active {
            return None;
        }
        self.process_text_input(text, view.settings_open, view.active_settings_tab)
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_ENV_ISOLATION.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: i18n::EnvIsolationKey::TabTitle.key().to_string(),
            icon_path: Some(IconName::ShieldAlert.asset_path().to_string()),
            priority: 45,
        }]
    }

    fn settings_tab_description(
        &self,
        tab_id: &str,
        _view: &WorkspaceRenderView<'_>,
    ) -> Option<String> {
        if tab_id == TAB_ENV_ISOLATION {
            Some(i18n::EnvIsolationKey::SettingsTabDesc.key().to_string())
        } else {
            None
        }
    }

    fn settings_sub_sections(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Vec<SettingsSubSectionDescriptor> {
        if tab_id != TAB_ENV_ISOLATION {
            return Vec::new();
        }
        let snapshot = self.shared.read().clone();
        settings_tab::build_env_sub_sections(&snapshot, view)
    }

    fn render_settings_overview_header(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_ENV_ISOLATION {
            return None;
        }
        let snapshot = self.shared.read().clone();
        Some(settings_tab::render_env_overview_header(
            &snapshot, view, sink,
        ))
    }

    fn render_settings_sub_section(
        &self,
        tab_id: &str,
        sub_section_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_ENV_ISOLATION {
            return None;
        }
        let snapshot = self.shared.read().clone();
        Some(settings_tab::render_settings_sub_section(
            &snapshot,
            sub_section_id,
            view,
            sink,
        ))
    }

    fn clear_settings_input_focus(&mut self) {
        let mut guard = self.shared.write();
        guard.guard_pattern_focused = false;
        if let Some(ed) = guard.editor.take()
            && let Some(rule) = guard.config.rules.iter_mut().find(|r| r.id == ed.rule_id)
        {
            ed.apply_to_rule(rule);
        }
    }

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        use i18n::EnvIsolationKey as K;
        let mut items = vec![
            SettingsSearchItem::new(TAB_ENV_ISOLATION, K::SettingsEnabledTitle.key())
                .with_anchor(settings_tab::SUB_ENV_VISUAL)
                .with_section(K::SettingsSectionVisuals.key())
                .with_keywords([
                    K::SettingsTitlebarTintTitle.key(),
                    K::SettingsBorderTitle.key(),
                    K::SettingsWatermarkTitle.key(),
                    K::SettingsWatermarkOpacity.key(),
                    K::SettingsTabAccentTitle.key(),
                    K::SettingsPaneBadgeTitle.key(),
                    K::SettingsTerminalBgTintTitle.key(),
                    K::SettingsAutoThemeTitle.key(),
                    "prod",
                    "staging",
                    "dev",
                    "environment",
                    "background tint",
                    "auto theme",
                ]),
            SettingsSearchItem::new(TAB_ENV_ISOLATION, K::SettingsDetectNestedRemoteTitle.key())
                .with_anchor(settings_tab::SUB_ENV_VISUAL)
                .with_section(K::SettingsSectionVisuals.key()),
            SettingsSearchItem::new(TAB_ENV_ISOLATION, K::SettingsSectionRules.key())
                .with_anchor(settings_tab::SUB_ENV_RULES)
                .with_keywords([K::SettingsAddRule.key(), K::SettingsResetPresets.key()]),
            SettingsSearchItem::new(TAB_ENV_ISOLATION, K::SettingsGuardEnabledTitle.key())
                .with_anchor(settings_tab::SUB_ENV_GUARD)
                .with_section(K::SettingsSectionGuard.key())
                .with_keywords([
                    K::SettingsGuardEnvsLabel.key(),
                    K::SettingsGuardAddPlaceholder.key(),
                    K::SettingsGuardSeverityWarning.key(),
                    K::SettingsGuardSeverityHigh.key(),
                    K::SettingsGuardSeverityCritical.key(),
                    "dangerous command",
                    "command guard",
                    "rm -rf",
                ]),
        ];
        if let Some(st) = self.shared.try_read() {
            for rule in &st.config.rules {
                items.push(
                    SettingsSearchItem::new(TAB_ENV_ISOLATION, rule.name.clone())
                        .with_anchor(settings_tab::SUB_ENV_RULES)
                        .with_section(K::SettingsSectionRules.key())
                        .with_keywords(rule.tag_aliases.iter().cloned())
                        .with_keywords(rule.host_patterns.iter().cloned()),
                );
            }
            for guard in &st.config.command_guard.rules {
                items.push(
                    SettingsSearchItem::new(TAB_ENV_ISOLATION, guard.pattern.clone())
                        .with_anchor(settings_tab::SUB_ENV_GUARD)
                        .with_section(K::SettingsSectionGuard.key()),
                );
            }
        }
        items
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_ENV_ISOLATION {
            return None;
        }
        let snapshot = self.shared.read().clone();
        Some(settings_tab::render_settings_tab(&snapshot, view, sink))
    }

    fn resolve_environment_style(&self, target: &SessionTarget) -> Option<EnvironmentVisualStyle> {
        let guard = self.shared.read();
        if !guard.active {
            return None;
        }
        guard.config.resolve_target(target)
    }

    fn resolve_environment_style_for_session(
        &self,
        session_id: SessionId,
        target: &SessionTarget,
    ) -> Option<EnvironmentVisualStyle> {
        let guard = self.shared.read();
        if !guard.active {
            return None;
        }
        guard.resolve_session(session_id, target)
    }

    fn render_pane_overlay(
        &self,
        ctx: &PaneOverlayContext<'_>,
        view: &WorkspaceRenderView<'_>,
        _sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        let guard = self.shared.read();
        if !guard.active {
            return Vec::new();
        }
        overlay::render_env_pane_overlay(&guard, ctx, view)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::Modifiers;
    use pawsh_core::{LocalShellConfig, Locale};
    use pawsh_plugin_api::PluginHost;
    use std::collections::HashSet;
    use std::path::PathBuf;

    fn ssh_target(label: &str, host: &str, env_tag: Option<&str>) -> SessionTarget {
        let mut target = SessionTarget::custom(
            "ssh",
            label,
            &serde_json::json!({ "host": host, "port": 22, "user": "ops" }),
        )
        .expect("serialize ssh payload");
        target.subtitle = Some(format!("ops@{host}"));
        if let Some(tag) = env_tag {
            target = target.with_env_tag(tag);
        }
        target
    }

    #[test]
    fn i18n_en_and_zh_cn_bundles_have_exact_key_parity() {
        let en_entries = i18n::BUNDLE_EN.collect_entries();
        let zh_entries = i18n::BUNDLE_ZH_CN.collect_entries();
        let en_keys: HashSet<&str> = en_entries.iter().map(|(k, _)| k.as_str()).collect();
        let zh_keys: HashSet<&str> = zh_entries.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(en_keys.len(), en_entries.len());
        assert_eq!(zh_keys.len(), zh_entries.len());
        assert_eq!(en_keys, zh_keys);
        for (_, v) in en_entries.iter().chain(zh_entries.iter()) {
            assert_ne!(v.trim(), "");
        }
        let cmd_en_entries = i18n::CMD_BUNDLE_EN.collect_entries();
        let cmd_zh_entries = i18n::CMD_BUNDLE_ZH_CN.collect_entries();
        let cmd_en: HashSet<&str> = cmd_en_entries.iter().map(|(k, _)| k.as_str()).collect();
        let cmd_zh: HashSet<&str> = cmd_zh_entries.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(cmd_en, cmd_zh);
    }

    #[test]
    fn glob_and_token_matcher_handles_hostnames_and_wildcards() {
        assert!(match_pattern("*.prod.*", "db-01.prod.internal"));
        assert!(match_pattern("prod-*", "PROD-API-2"));
        assert!(match_pattern("*-stg", "payments-stg"));
        assert!(match_pattern("qa-?", "qa-1"));
        assert!(!match_pattern("qa-?", "qa-12"));
        assert!(match_pattern("staging", "eu-staging-web"));
        assert!(!match_pattern("prod", "reproduce-bug"));
    }

    #[test]
    fn resolves_explicit_env_tag_before_host_patterns_and_respects_layer_toggles() {
        let mut cfg = EnvIsolationConfig::default();

        // Explicit env_tag wins even if hostname looks like dev
        let override_prod = ssh_target("dev-jumpbox", "dev-1.internal", Some("production"));
        let style = cfg.resolve_target(&override_prod).expect("resolved prod");
        assert_eq!(style.id, "prod");
        assert_eq!(style.label, "PRODUCTION");
        assert!(style.require_broadcast_confirm);
        assert!(style.titlebar_tint.is_some());
        assert!(style.border_color.is_some());
        assert_eq!(style.watermark_text.as_deref(), Some("PRODUCTION"));

        // Hostname pattern in config_json matches even when label is generic
        let by_host = ssh_target("Primary DB", "pg-01.prod.us-east.corp", None);
        assert_eq!(cfg.resolve_target(&by_host).unwrap().id, "prod");

        // Staging / Dev / Testing / Sandbox presets resolve cleanly
        assert_eq!(
            cfg.resolve_target(&ssh_target("api", "api.staging.corp", None))
                .unwrap()
                .id,
            "staging"
        );
        assert_eq!(
            cfg.resolve_target(&ssh_target("dev-box", "10.0.0.5", None))
                .unwrap()
                .id,
            "dev"
        );
        assert_eq!(
            cfg.resolve_target(&ssh_target("qa-runner", "10.0.0.6", None))
                .unwrap()
                .id,
            "testing"
        );
        assert_eq!(
            cfg.resolve_target(&ssh_target("lab-01", "10.0.0.7", None))
                .unwrap()
                .id,
            "sandbox"
        );

        // Unmatched plain local shell returns None
        let local = SessionTarget::local(&LocalShellConfig::default());
        assert!(cfg.resolve_target(&local).is_none());

        // Disabling individual visual layers masks only those fields
        cfg.enable_titlebar_tint = false;
        cfg.enable_watermark = false;
        let masked = cfg.resolve_target(&by_host).unwrap();
        assert!(masked.titlebar_tint.is_none());
        assert!(masked.watermark_text.is_none());
        assert!(masked.border_color.is_some());
        assert!(masked.tab_accent.is_some());

        // Master disable returns None for everything
        cfg.enabled = false;
        assert!(cfg.resolve_target(&override_prod).is_none());
    }

    #[test]
    fn config_roundtrips_toml_and_custom_rule_crud_emits_refresh() {
        let shared = Arc::new(RwLock::new(EnvIsolationState::default()));
        let ui = EnvIsolationUiPlugin {
            shared: Arc::clone(&shared),
        };
        shared.write().activate_with(None);

        // Add custom rule
        let actions = ui.process_message(EnvIsolationMessage::AddCustomRule);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::RefreshEnvironment))
        );
        assert_eq!(shared.read().config.rules.len(), 6);
        let custom_id = shared.read().config.rules[5].id.clone();

        // Edit patterns via inline editor paste + Enter
        ui.process_message(EnvIsolationMessage::FocusEditField(EditField::HostPatterns));
        let ks_clear = Keystroke {
            modifiers: Modifiers::control(),
            key: "backspace".to_string(),
            key_char: None,
        };
        ui.process_key_down(&ks_clear, true, Some(TAB_ENV_ISOLATION));
        ui.process_paste("*.canary.*, canary-*", true, Some(TAB_ENV_ISOLATION));
        ui.process_message(EnvIsolationMessage::FinishEditRule);

        let canary = ssh_target("Canary Edge", "edge-1.canary.corp", None);
        let resolved = ui
            .resolve_environment_style(&canary)
            .expect("custom canary rule matched");
        assert_eq!(resolved.id, custom_id);

        // Round-trip config via TOML
        let saved = shared.read().config.to_toml();
        let reloaded = EnvIsolationConfig::from_toml(Some(&saved));
        assert_eq!(reloaded.rules.len(), 6);
        assert_eq!(reloaded.resolve_target(&canary).unwrap().id, custom_id);

        // Delete custom rule works; built-in rules cannot be deleted
        ui.process_message(EnvIsolationMessage::DeleteRule(custom_id));
        ui.process_message(EnvIsolationMessage::DeleteRule("prod".to_string()));
        assert_eq!(shared.read().config.rules.len(), 5);
        assert!(shared.read().config.rules.iter().any(|r| r.id == "prod"));
    }

    #[test]
    fn lifecycle_registers_translations_hooks_commands_and_purges_on_deactivate() {
        let (domain, ui) = create_plugin();
        let mut host = PluginHost::new();
        let id = host.register(domain).unwrap();

        host.activate_configured(
            &pawsh_plugin_api::PluginsConfig::default(),
            &PathBuf::from("/tmp"),
        );
        assert!(host.is_active(&id));
        assert!(host.hook_mask().is_active(HookFlags::ON_LOCALE_CHANGED));
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_TOGGLE_ISOLATION))
                .is_some()
        );

        assert_eq!(
            host.i18n().t("env_isolation.tab.title"),
            "Environment Isolation"
        );
        host.i18n().set_locale(Locale::ZhCn);
        assert_eq!(host.i18n().t("env_isolation.tab.title"), "环境视觉隔离");

        let prod = ssh_target("Prod", "prod-web-1", None);
        assert_eq!(ui.resolve_environment_style(&prod).unwrap().id, "prod");

        host.deactivate_plugin(&id).unwrap();
        assert!(ui.resolve_environment_style(&prod).is_none());
        assert!(host.hook_mask().is_empty());
        assert_eq!(host.commands().all(), []);
    }

    #[test]
    fn rule_editor_selection_copy_paste_and_ime_work() {
        let shared = Arc::new(RwLock::new(EnvIsolationState::default()));
        let ui = EnvIsolationUiPlugin {
            shared: Arc::clone(&shared),
        };
        shared.write().activate_with(None);

        ui.process_message(EnvIsolationMessage::AddCustomRule);
        let name_len = shared
            .read()
            .editor
            .as_ref()
            .unwrap()
            .edit_for(EditField::Name)
            .len();
        ui.process_message(EnvIsolationMessage::SetFieldSelection {
            field: EditField::Name,
            anchor: Some(0),
            cursor: name_len,
        });
        assert!(
            ui.process_text_input("金丝雀环境", true, Some(TAB_ENV_ISOLATION))
                .is_some()
        );
        {
            let guard = shared.read();
            let ed = guard.editor.as_ref().unwrap();
            assert_eq!(ed.name_edit.text(), "金丝雀环境");
        }

        // Select part of badge field, copy, and paste-replace
        ui.process_message(EnvIsolationMessage::FocusEditField(EditField::BadgeLabel));
        let badge_len = shared
            .read()
            .editor
            .as_ref()
            .unwrap()
            .edit_for(EditField::BadgeLabel)
            .len();
        ui.process_message(EnvIsolationMessage::SetFieldSelection {
            field: EditField::BadgeLabel,
            anchor: Some(0),
            cursor: badge_len,
        });
        assert!(
            ui.process_paste("CANARY", true, Some(TAB_ENV_ISOLATION))
                .is_some()
        );
        ui.process_message(EnvIsolationMessage::SetFieldSelection {
            field: EditField::BadgeLabel,
            anchor: Some(0),
            cursor: 3,
        });
        assert_eq!(
            shared
                .read()
                .editor
                .as_ref()
                .unwrap()
                .edit_for(EditField::BadgeLabel)
                .copy_text(false)
                .as_deref(),
            Some("CAN")
        );

        // Shift+Tab cycles backward and modified Ctrl+Tab / Ctrl+Enter are ignored cleanly.
        let ks_shift_tab = Keystroke {
            modifiers: Modifiers::shift(),
            key: "tab".to_string(),
            key_char: None,
        };
        assert!(
            ui.process_key_down(&ks_shift_tab, true, Some(TAB_ENV_ISOLATION))
                .is_some()
        );
        assert_eq!(
            shared.read().editor.as_ref().unwrap().focused_field,
            EditField::Name
        );
        let ks_ctrl_enter = Keystroke {
            modifiers: Modifiers::control(),
            key: "enter".to_string(),
            key_char: None,
        };
        assert!(
            ui.process_key_down(&ks_ctrl_enter, true, Some(TAB_ENV_ISOLATION))
                .is_none()
        );
        assert!(shared.read().editor.is_some());
    }

    #[test]
    fn dangerous_command_guard_intercepts_prod_and_staging_but_allows_dev() {
        let (domain, _ui) = create_plugin();
        let mut host = PluginHost::new();
        let id = host.register(domain).unwrap();
        host.activate_configured(
            &pawsh_plugin_api::PluginsConfig::default(),
            &PathBuf::from("/tmp"),
        );
        assert!(host.hook_mask().is_active(HookFlags::ON_COMMAND_INTERCEPT));

        let make_ctx = |cmd: &str, env_tag: Option<&str>| CommandExecutionContext {
            session_id: SessionId::new(),
            pane_id: None,
            command: cmd.to_string(),
            cwd: Some("/srv/app".to_string()),
            transport_id: "ssh".to_string(),
            session_label: "app-01".to_string(),
            env_tag: env_tag.map(str::to_string),
            from_paste: false,
        };

        // Every one of the 13 curated dangerous patterns triggers Confirm in PROD & STAGING
        let dangerous_samples = [
            "sudo rm -rf /var/data",
            "rm -fr ./build",
            "mkfs.ext4 /dev/sdb1",
            "dd if=/dev/zero of=/dev/sda",
            "psql -c 'drop table users;'",
            "DROP DATABASE analytics;",
            "truncate table audit_logs;",
            "sudo reboot",
            "shutdown -h now",
            "poweroff",
            "kubectl delete pod api-0 -n prod",
            "terraform destroy -auto-approve",
            "chmod -R 777 /etc",
            ":(){:|:&};:",
        ];
        for sample in dangerous_samples {
            let prod_dec = host.evaluate_command_intercept(&make_ctx(sample, Some("prod")));
            assert!(
                prod_dec.requires_confirmation(),
                "expected Confirm in prod for `{sample}`, got {prod_dec:?}"
            );
            let stg_dec = host.evaluate_command_intercept(&make_ctx(sample, Some("staging")));
            assert!(
                stg_dec.requires_confirmation(),
                "expected Confirm in staging for `{sample}`, got {stg_dec:?}"
            );
            // Must allow in DEV and untagged local sessions by default
            assert!(
                host.evaluate_command_intercept(&make_ctx(sample, Some("dev")))
                    .is_allowed(),
                "dev should allow `{sample}`"
            );
            assert!(
                host.evaluate_command_intercept(&make_ctx(sample, None))
                    .is_allowed(),
                "untagged session should allow `{sample}`"
            );
        }

        // Benign commands in PROD must pass through cleanly without false positives
        for safe in [
            "ls -la /var/log",
            "cat reboot_notes.txt",
            "kubectl get pods",
            "terraform plan",
            "echo shutdown_complete",
        ] {
            assert!(
                host.evaluate_command_intercept(&make_ctx(safe, Some("prod")))
                    .is_allowed(),
                "safe command `{safe}` should not trigger guard"
            );
        }

        // Tag alias resolution: "production" -> prod, "stg" -> staging
        assert!(
            host.evaluate_command_intercept(&make_ctx("rm -rf /tmp/x", Some("production")))
                .requires_confirmation()
        );
        assert!(
            host.evaluate_command_intercept(&make_ctx("kubectl delete deploy web", Some("stg")))
                .requires_confirmation()
        );

        // Deactivating plugin clears ON_COMMAND_INTERCEPT hook cleanly
        host.deactivate_plugin(&id).unwrap();
        assert!(!host.hook_mask().is_active(HookFlags::ON_COMMAND_INTERCEPT));
        assert!(
            host.evaluate_command_intercept(&make_ctx("rm -rf /", Some("prod")))
                .is_allowed()
        );
    }

    #[test]
    fn custom_regex_guard_rule_matches_and_roundtrips_toml() {
        let shared = Arc::new(RwLock::new(EnvIsolationState::default()));
        let ui = EnvIsolationUiPlugin {
            shared: Arc::clone(&shared),
        };
        shared.write().activate_with(None);

        ui.process_message(EnvIsolationMessage::FocusGuardPatternInput);
        ui.process_message(EnvIsolationMessage::ToggleGuardNewIsRegex);
        ui.process_text_input(
            r"(?i)\bredis-cli\s+.*(flushall|flushdb)\b",
            true,
            Some(TAB_ENV_ISOLATION),
        );
        ui.process_message(EnvIsolationMessage::AddCustomGuardRule);

        let saved = shared.read().config.to_toml();
        let reloaded = EnvIsolationConfig::from_toml(Some(&saved));
        let custom_rule = reloaded
            .command_guard
            .rules
            .iter()
            .find(|r| r.is_regex)
            .expect("reloaded custom regex rule");
        assert!(
            custom_rule.has_precompiled_regex(),
            "custom regex rules must be precompiled on config load"
        );
        let ctx = CommandExecutionContext {
            session_id: SessionId::new(),
            pane_id: None,
            command: "redis-cli -h 10.0.0.2 FLUSHALL".to_string(),
            cwd: None,
            transport_id: "ssh".to_string(),
            session_label: "prod-redis".to_string(),
            env_tag: Some("prod".to_string()),
            from_paste: false,
        };
        let decision = reloaded.command_guard.evaluate(&ctx, &reloaded.rules);
        assert!(decision.requires_confirmation());

        // Safe redis read command does not trigger
        let safe_ctx = CommandExecutionContext {
            command: "redis-cli GET health".to_string(),
            ..ctx
        };
        assert!(
            reloaded
                .command_guard
                .evaluate(&safe_ctx, &reloaded.rules)
                .is_allowed()
        );
    }

    #[test]
    fn smart_isolation_avoids_local_and_negated_false_positives_and_tracks_nested_ssh() {
        let shared = Arc::new(RwLock::new(EnvIsolationState::default()));
        let domain = Box::new(EnvIsolationPlugin {
            shared: Arc::clone(&shared),
        });
        let ui = EnvIsolationUiPlugin { shared };
        let mut host = PluginHost::new();
        let id = host.register(domain).unwrap();
        host.activate_configured(
            &pawsh_plugin_api::PluginsConfig::default(),
            &PathBuf::from("/tmp"),
        );

        // 1. Untagged local shell never triggers heuristic host patterns even if labeled "Production Shell"
        let local_cfg = LocalShellConfig {
            program: Some(r"C:\dev\pwsh.exe".to_string()),
            ..LocalShellConfig::default()
        };
        let mut local_target = SessionTarget::local(&local_cfg);
        local_target.label = "Production Shell".to_string();
        assert!(ui.resolve_environment_style(&local_target).is_none());

        // 2. Negated prod hostnames never resolve to prod
        for non_prod in [
            "non-prod-01.corp",
            "reproduction-lab.corp",
            "dev-prod-mirror.corp",
            "nonproduction.internal",
        ] {
            let t = ssh_target(non_prod, non_prod, None);
            assert_ne!(
                ui.resolve_environment_style(&t).map(|s| s.id),
                Some("prod".to_string()),
                "expected `{non_prod}` not to match prod"
            );
        }
        assert_eq!(
            ui.resolve_environment_style(&ssh_target("pre-prod-api", "pre-prod-api.corp", None))
                .map(|s| s.id),
            Some("staging".to_string())
        );

        // 3. Jump host is secondary: dev host through prod-bastion -> dev; opaque IP -> prod
        let mut dev_via_prod = ssh_target("dev-api", "dev-api.corp", None);
        dev_via_prod.payload["jump_host"] = serde_json::json!("prod-bastion.corp");
        assert_eq!(
            ui.resolve_environment_style(&dev_via_prod).map(|s| s.id),
            Some("dev".to_string())
        );
        let mut ip_via_prod = ssh_target("app", "10.99.0.10", None);
        ip_via_prod.payload["jump_host"] = serde_json::json!("prod-bastion.corp");
        assert_eq!(
            ui.resolve_environment_style(&ip_via_prod).map(|s| s.id),
            Some("prod".to_string())
        );

        // 4. Nested SSH inside a local shell isolates ONLY that session and auto-reverts on exit
        let sid_a = SessionId::new();
        let sid_b = SessionId::new();
        let plain_local = SessionTarget::local(&LocalShellConfig::default());
        host.dispatch_host_event(&HostEvent::SessionOpened {
            session_id: sid_a,
            target: plain_local.clone(),
        });
        host.dispatch_host_event(&HostEvent::SessionOpened {
            session_id: sid_b,
            target: plain_local.clone(),
        });
        // Local machine hostname named `prod-laptop` must NEVER trigger isolation on idle local shell
        let local_cwd_actions = host.dispatch_host_event(&HostEvent::SessionCwdUpdated(
            pawsh_plugin_api::SessionCwdUpdate {
                session_id: sid_a,
                pane_id: None,
                cwd: "/home/dev".to_string(),
                hostname: Some("prod-laptop".to_string()),
                raw_uri: Some("file://prod-laptop/home/dev".to_string()),
            },
        ));
        assert!(local_cwd_actions.is_empty());
        assert!(
            ui.resolve_environment_style_for_session(sid_a, &plain_local)
                .is_none()
        );

        let ssh_actions = host.dispatch_host_event(&HostEvent::SessionRunningCommandChanged {
            session_id: sid_a,
            command: Some("ssh ops@prod-web-01".to_string()),
        });
        assert!(
            ssh_actions
                .iter()
                .any(|a| matches!(a, HostAction::RefreshEnvironment))
        );
        assert_eq!(
            ui.resolve_environment_style_for_session(sid_a, &plain_local)
                .map(|s| s.id),
            Some("prod".to_string())
        );
        assert!(
            ui.resolve_environment_style_for_session(sid_b, &plain_local)
                .is_none()
        );

        // Exiting SSH reverts cleanly
        let exit_actions = host.dispatch_host_event(&HostEvent::SessionRunningCommandChanged {
            session_id: sid_a,
            command: None,
        });
        assert!(
            exit_actions
                .iter()
                .any(|a| matches!(a, HostAction::RefreshEnvironment))
        );
        assert!(
            ui.resolve_environment_style_for_session(sid_a, &plain_local)
                .is_none()
        );

        // 5. SSH to opaque IP with remote OSC 7 hostname `prod-web-01` triggers prod and reverts
        host.dispatch_host_event(&HostEvent::SessionRunningCommandChanged {
            session_id: sid_a,
            command: Some("ssh 10.99.0.10".to_string()),
        });
        assert!(
            ui.resolve_environment_style_for_session(sid_a, &plain_local)
                .is_none()
        );
        // Same hostname as local laptop is ignored
        host.dispatch_host_event(&HostEvent::SessionCwdUpdated(
            pawsh_plugin_api::SessionCwdUpdate {
                session_id: sid_a,
                pane_id: None,
                cwd: "/srv".to_string(),
                hostname: Some("prod-laptop".to_string()),
                raw_uri: None,
            },
        ));
        assert!(
            ui.resolve_environment_style_for_session(sid_a, &plain_local)
                .is_none()
        );
        let remote_cwd_actions = host.dispatch_host_event(&HostEvent::SessionCwdUpdated(
            pawsh_plugin_api::SessionCwdUpdate {
                session_id: sid_a,
                pane_id: None,
                cwd: "/srv".to_string(),
                hostname: Some("prod-web-01".to_string()),
                raw_uri: None,
            },
        ));
        assert!(
            remote_cwd_actions
                .iter()
                .any(|a| matches!(a, HostAction::RefreshEnvironment))
        );
        assert_eq!(
            ui.resolve_environment_style_for_session(sid_a, &plain_local)
                .map(|s| s.id),
            Some("prod".to_string())
        );
        host.dispatch_host_event(&HostEvent::SessionRunningCommandChanged {
            session_id: sid_a,
            command: None,
        });
        assert!(
            ui.resolve_environment_style_for_session(sid_a, &plain_local)
                .is_none()
        );

        // 6. EnvironmentStylePolicy enforces master toggle, layer toggles, disabled rules & host opt-out
        let policy = host
            .services()
            .get::<Arc<dyn EnvironmentStylePolicy>>()
            .expect("EnvironmentStylePolicy registered");
        assert_eq!(
            policy
                .resolve_override_preset("prod", &plain_local)
                .map(|s| s.id),
            Some("prod".to_string())
        );
        let mut opt_out = plain_local.clone();
        opt_out.payload = serde_json::json!({ "environment": { "enabled": false } });
        assert!(policy.resolve_override_preset("prod", &opt_out).is_none());

        ui.process_message(EnvIsolationMessage::SetWatermark(false));
        assert!(
            policy
                .resolve_override_preset("prod", &plain_local)
                .unwrap()
                .watermark_text
                .is_none()
        );

        ui.process_message(EnvIsolationMessage::ToggleRuleEnabled("prod".to_string()));
        assert!(
            policy
                .resolve_override_preset("prod", &plain_local)
                .is_none()
        );
        ui.process_message(EnvIsolationMessage::ToggleRuleEnabled("prod".to_string()));

        ui.process_message(EnvIsolationMessage::SetEnabled(false));
        assert!(
            policy
                .resolve_override_preset("prod", &plain_local)
                .is_none()
        );

        host.deactivate_plugin(&id).unwrap();
    }

    #[test]
    fn env_isolation_auto_theme_and_subtle_bg_tint_configure_and_revert_on_deactivate() {
        let shared = Arc::new(RwLock::new(EnvIsolationState::default()));
        let mut host = PluginHost::new();
        let domain = Box::new(EnvIsolationPlugin {
            shared: Arc::clone(&shared),
        });
        let ui = EnvIsolationUiPlugin {
            shared: Arc::clone(&shared),
        };
        let id = host.register(domain).unwrap();
        let mut plugins_cfg = pawsh_plugin_api::PluginsConfig::default();
        plugins_cfg.set_enabled(PLUGIN_ID, true);
        host.activate_configured(&plugins_cfg, &PathBuf::from("/tmp"));

        let prod_target = SessionTarget::custom(
            "ssh",
            "prod-web",
            &serde_json::json!({ "host": "web-01.prod.internal" }),
        )
        .unwrap()
        .with_env_tag("prod");

        // By default, terminal bg tint and auto theme are opt-in (disabled).
        let default_style = ui
            .resolve_environment_style(&prod_target)
            .expect("prod style active");
        assert_eq!(default_style.terminal_theme_id, None);
        assert_eq!(default_style.terminal_bg_tint, None);
        assert!((default_style.terminal_bg_tint_alpha - 0.0).abs() < 1e-6);

        // Enable subtle terminal bg tint + intensity scaling and auto-theme for prod tier.
        let actions = ui.process_message(EnvIsolationMessage::SetTerminalBgTint(true));
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::RefreshEnvironment))
        );
        let _ = ui.process_message(EnvIsolationMessage::SetBgTintIntensity(1.5));
        let _ = ui.process_message(EnvIsolationMessage::SetAutoTheme(true));
        let _ = ui.process_message(EnvIsolationMessage::SetRuleThemeId {
            rule_id: "prod".to_string(),
            theme_id: Some("rose-pine".to_string()),
        });

        let active_style = ui
            .resolve_environment_style(&prod_target)
            .expect("prod style with tint & theme");
        assert_eq!(active_style.terminal_theme_id.as_deref(), Some("rose-pine"));
        assert!(active_style.terminal_bg_tint.is_some());
        assert!(active_style.terminal_bg_tint_alpha > 0.08);
        assert!(
            active_style.terminal_bg_tint_alpha
                <= EnvironmentVisualStyle::MAX_TERMINAL_BG_TINT_ALPHA
        );

        // Legacy TOML without the new fields still parses cleanly with opt-in defaults.
        let legacy_toml: toml::Value = toml::from_str(
            r"
enabled = true
enable_titlebar_tint = true
",
        )
        .unwrap();
        let parsed = EnvIsolationConfig::from_toml(Some(&legacy_toml));
        assert!(!parsed.enable_terminal_bg_tint);
        assert!(!parsed.enable_auto_theme);
        assert!((parsed.bg_tint_intensity - 1.0).abs() < 1e-6);

        // Hot-disabling the plugin immediately clears resolved style (reverting open panes).
        host.deactivate_plugin(&id).unwrap();
        assert!(ui.resolve_environment_style(&prod_target).is_none());
    }

    #[test]
    fn env_isolation_sub_menus_anchors_and_focus_gating_work() {
        use gpui_kit::{px, size};
        use pawsh_core::{I18nRegistry, TabId, ThemeTone, WindowId};
        use pawsh_plugin_api::{CommandRegistry, ServiceRegistry};
        use pawsh_ui::{
            ActiveSessionsDisplay, ChromeLayoutState, MotionPolicy, ResolvedTheme,
            TerminalSettings, host_action_sink,
        };

        let shared = Arc::new(RwLock::new(EnvIsolationState::default()));
        shared.write().activate_with(None);
        let mut ui = EnvIsolationUiPlugin {
            shared: Arc::clone(&shared),
        };

        let theme = ResolvedTheme::core_default();
        let motion = MotionPolicy::instant();
        let reg = I18nRegistry::with_core_bundles(Locale::En);
        reg.register_bundles(&PluginId::from(PLUGIN_ID), i18n::BUNDLES);
        let i18n = reg.snapshot();
        let terminal_settings = TerminalSettings::default();
        let commands = CommandRegistry::new();
        let services = ServiceRegistry::new();
        let sink = host_action_sink(|_, _, _| {});

        let make_view = |sub: Option<&'static str>| WorkspaceRenderView {
            window_id: WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &terminal_settings,
            active_sessions_display: ActiveSessionsDisplay::default(),
            chrome_layout: ChromeLayoutState::default(),
            tabs: &[],
            active_tab: TabId::new(),
            active_pane: None,
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: size(px(1200.0), px(800.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: true,
            active_settings_tab: Some(TAB_ENV_ISOLATION),
            active_settings_sub_section: sub,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };

        let overview = make_view(None);
        assert!(
            ui.settings_tab_description(TAB_ENV_ISOLATION, &overview)
                .is_some()
        );
        let subs = ui.settings_sub_sections(TAB_ENV_ISOLATION, &overview);
        let ids: Vec<&str> = subs.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["visual", "guard", "rules"]);
        assert!(
            ui.render_settings_overview_header(TAB_ENV_ISOLATION, &overview, &sink)
                .is_some()
        );
        assert!(
            ui.render_settings_tab(TAB_ENV_ISOLATION, &overview, &sink)
                .is_some()
        );
        for id in &ids {
            assert!(
                ui.render_settings_sub_section(TAB_ENV_ISOLATION, id, &overview, &sink)
                    .is_some()
            );
        }
        for item in ui.settings_search_items(&overview) {
            assert!(
                item.anchor_id.as_deref().is_some_and(|a| ids.contains(&a)),
                "search item {} must target a valid sub-section anchor",
                item.title
            );
        }

        // Unfocused overview does not capture input.
        assert!(!ui.wants_input(&overview));

        // Guard input only captures in guard sub-section, never visual or rules.
        shared.write().guard_pattern_focused = true;
        assert!(ui.wants_input(&make_view(Some("guard"))));
        assert!(!ui.wants_input(&make_view(Some("visual"))));
        assert!(!ui.wants_input(&make_view(Some("rules"))));

        // clear_settings_input_focus clears both guard focus and open rule editor.
        let rule_id = shared.read().config.rules[0].id.clone();
        ui.process_message(EnvIsolationMessage::StartEditRule(rule_id));
        assert!(shared.read().editor.is_some());
        assert!(ui.wants_input(&make_view(Some("rules"))));
        assert!(!ui.wants_input(&make_view(Some("visual"))));
        ui.clear_settings_input_focus();
        assert!(!shared.read().guard_pattern_focused);
        assert!(shared.read().editor.is_none());
        assert!(!ui.wants_input(&overview));
    }
}
