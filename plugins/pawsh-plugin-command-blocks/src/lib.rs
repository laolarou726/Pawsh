//! Semantic Command Blocks (OSC 133) plugin (`pawsh.command_blocks`) for Pawsh.
//!
//! Renders non-obtrusive left-gutter status stripes and top-right compact action pills
//! (exit code, execution duration, start timestamp, collapse/expand, copy command, copy output)
//! on terminal panes reporting OSC 133 command blocks via `PaneOverlayContext.visible_blocks`.

pub mod i18n;
pub mod overlay;
pub mod shell_config;
pub mod state;

mod settings_tab;

pub use shell_config::{
    AutoConfigureReport, ProfileIntegrationStatus, ShellProfileEnv, ShellProfileTarget,
};
pub use state::{
    AutoConfigFeedback, AutoConfigFeedbackKind, CommandBlocksConfig, CommandBlocksMessage,
    CommandBlocksState, ShellKind, format_exit_code, format_hms_in_tz, format_local_hms,
    format_running_duration_ms, format_utc_hms,
};

use gpui_kit::{AnyElement, App, Window};
use parking_lot::RwLock;
use pawsh_core::PluginId;
use pawsh_plugin_api::{
    CommandId, CommandSpec, HookFlags, HostAction, HostEvent, PawshPlugin, PluginActivateContext,
    PluginCapabilities, PluginCategory, PluginDeactivateContext, PluginInitContext, PluginManifest,
    PluginResult, SettingsSearchItem, SettingsTabDescriptor,
};
use pawsh_ui::{HostActionSink, IconName, PaneOverlayContext, UiPlugin, WorkspaceRenderView};
use std::any::Any;
use std::path::Path;
use std::sync::Arc;

pub const PLUGIN_ID: &str = "pawsh.command_blocks";
pub const TAB_COMMAND_BLOCKS: &str = "command_blocks";
pub const CMD_TOGGLE_BLOCKS: &str = "command_blocks.toggle";
pub const CMD_OPEN_SETTINGS: &str = "command_blocks.open_settings";
pub const CMD_AUTO_CONFIGURE: &str = "command_blocks.auto_configure";

const CAPABILITIES: PluginCapabilities = PluginCapabilities::PANE_OVERLAY_UI
    .union(PluginCapabilities::SETTINGS_UI)
    .union(PluginCapabilities::COMMANDS)
    .union(PluginCapabilities::SESSION_HOOKS)
    .union(PluginCapabilities::CONFIG_STORAGE);

/// Constructs the paired domain (`PawshPlugin`) and GPUI UI (`UiPlugin`) instances for
/// `pawsh.command_blocks` sharing synchronized configuration & block state.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let shared = Arc::new(RwLock::new(CommandBlocksState::default()));
    (
        Box::new(CommandBlocksPlugin {
            shared: Arc::clone(&shared),
        }),
        Box::new(CommandBlocksUiPlugin { shared }),
    )
}

/// Zero-UI lifecycle plugin registering `en`/`zh-CN` translations, commands, and OSC 133 hooks.
pub struct CommandBlocksPlugin {
    shared: Arc<RwLock<CommandBlocksState>>,
}

impl PawshPlugin for CommandBlocksPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Command Blocks (OSC 133)",
            version: env!("CARGO_PKG_VERSION"),
            description: "Semantic shell command block gutters, exit codes, duration, collapse/expand, and quick copy actions.",
            author: "Pawsh",
            category: PluginCategory::Utility,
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
            HookFlags::ON_COMMAND_BLOCK
                | HookFlags::ON_LOCALE_CHANGED
                | HookFlags::ON_SESSION_CLOSED,
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_TOGGLE_BLOCKS, PLUGIN_ID, "Toggle Command Blocks")
                .with_description("Show or hide OSC 133 semantic command block decorations")
                .with_category("Terminal")
                .with_icon(IconName::SquareTerminal.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_OPEN_SETTINGS, PLUGIN_ID, "Open Command Blocks Settings")
                .with_description(
                    "Configure OSC 133 command block display and copy shell integration scripts",
                )
                .with_category("Terminal")
                .with_icon(IconName::SquareTerminal.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_AUTO_CONFIGURE,
                PLUGIN_ID,
                "Auto-Configure Shell Integration (OSC 133)",
            )
            .with_description(
                "Detect local shells and install Pawsh's OSC 133 command block integration automatically",
            )
            .with_category("Terminal")
            .with_icon(IconName::Sparkles.asset_path()),
        )?;
        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        self.shared.write().deactivate();
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        self.shared.write().config = CommandBlocksConfig::from_toml(Some(config));
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::CommandBlockUpdated {
                session_id,
                block_id,
                marker,
            } => {
                self.shared
                    .write()
                    .record_block_event(*session_id, *block_id, *marker);
                vec![HostAction::NotifyPluginUi]
            }
            HostEvent::SessionClosed { session_id } => {
                self.shared.write().forget_session(*session_id);
                Vec::new()
            }
            HostEvent::LocaleChanged(_) => vec![HostAction::NotifyPluginUi],
            _ => Vec::new(),
        }
    }
}

/// GPUI 0.3 UI companion plugin for `pawsh.command_blocks`.
pub struct CommandBlocksUiPlugin {
    shared: Arc<RwLock<CommandBlocksState>>,
}

impl CommandBlocksUiPlugin {
    fn feedback_from_report(report: AutoConfigureReport, was_remove: bool) -> AutoConfigFeedback {
        let kind = if report.error_count() > 0 {
            AutoConfigFeedbackKind::Error
        } else if report.any_changed() {
            AutoConfigFeedbackKind::Success
        } else {
            AutoConfigFeedbackKind::Info
        };
        AutoConfigFeedback {
            kind,
            report,
            was_remove,
        }
    }

    /// Pure message handler usable both from GPUI `handle_message` and headless unit tests.
    pub fn process_message(&self, msg: &CommandBlocksMessage) -> Vec<HostAction> {
        let needs_env = matches!(
            msg,
            CommandBlocksMessage::AutoConfigureShell(_)
                | CommandBlocksMessage::AutoConfigureAllDetected
                | CommandBlocksMessage::RemoveShellIntegration(_)
                | CommandBlocksMessage::RefreshShellProfiles
        );
        if needs_env {
            let env = ShellProfileEnv::detect_host();
            self.process_message_with_env(msg, &env)
        } else {
            let env = ShellProfileEnv::default();
            self.process_message_with_env(msg, &env)
        }
    }

    /// Testable message handler accepting an explicit [`ShellProfileEnv`].
    pub fn process_message_with_env(
        &self,
        msg: &CommandBlocksMessage,
        env: &ShellProfileEnv,
    ) -> Vec<HostAction> {
        let mut guard = self.shared.write();
        match *msg {
            CommandBlocksMessage::SetEnabled(v) => guard.config.enabled = v,
            CommandBlocksMessage::SetShowGutter(v) => guard.config.show_gutter = v,
            CommandBlocksMessage::SetShowExitCode(v) => guard.config.show_exit_code = v,
            CommandBlocksMessage::SetShowDuration(v) => guard.config.show_duration = v,
            CommandBlocksMessage::SetShowTimestamp(v) => guard.config.show_timestamp = v,
            CommandBlocksMessage::SetShowCopyActions(v) => guard.config.show_copy_actions = v,
            CommandBlocksMessage::SetShowRunningIndicator(v) => {
                guard.config.show_running_indicator = v;
            }
            CommandBlocksMessage::SelectShell(shell) => {
                guard.selected_shell = shell;
                if guard.last_copied_shell != Some(shell) {
                    guard.last_copied_shell = None;
                }
                return vec![HostAction::NotifyPluginUi];
            }
            CommandBlocksMessage::CopyShellSnippet(shell) => {
                guard.selected_shell = shell;
                guard.last_copied_shell = Some(shell);
                return vec![
                    HostAction::WriteClipboard(shell.integration_snippet().to_string()),
                    HostAction::NotifyPluginUi,
                ];
            }
            CommandBlocksMessage::AutoConfigureShell(shell) => {
                guard.selected_shell = shell;
                let report = shell_config::configure_shell(shell, env);
                guard.last_feedback = Some(Self::feedback_from_report(report, false));
                guard.refresh_profiles_with(env);
                return vec![HostAction::NotifyPluginUi];
            }
            CommandBlocksMessage::AutoConfigureAllDetected => {
                let report = shell_config::configure_all_detected(env);
                guard.last_feedback = Some(Self::feedback_from_report(report, false));
                guard.refresh_profiles_with(env);
                return vec![HostAction::NotifyPluginUi];
            }
            CommandBlocksMessage::RemoveShellIntegration(shell) => {
                guard.selected_shell = shell;
                let report = shell_config::remove_shell(shell, env);
                guard.last_feedback = Some(Self::feedback_from_report(report, true));
                guard.refresh_profiles_with(env);
                return vec![HostAction::NotifyPluginUi];
            }
            CommandBlocksMessage::RefreshShellProfiles => {
                guard.refresh_profiles_with(env);
                return vec![HostAction::NotifyPluginUi];
            }
            CommandBlocksMessage::OpenNewLocalTab => {
                return vec![HostAction::CloseSettings, HostAction::OpenLocalTab];
            }
            CommandBlocksMessage::ResetDefaults => {
                guard.config = CommandBlocksConfig::default();
            }
        }
        HostAction::save_plugin_config_and_notify(PLUGIN_ID, guard.config.to_toml())
    }

    /// Pure command handler usable without a live GPUI window.
    pub fn dispatch_command(&self, command_id: &CommandId) -> Vec<HostAction> {
        if command_id.as_str() == CMD_AUTO_CONFIGURE {
            let env = ShellProfileEnv::detect_host();
            self.dispatch_command_with_env(command_id, &env)
        } else {
            let env = ShellProfileEnv::default();
            self.dispatch_command_with_env(command_id, &env)
        }
    }

    /// Testable command handler accepting an explicit [`ShellProfileEnv`].
    pub fn dispatch_command_with_env(
        &self,
        command_id: &CommandId,
        env: &ShellProfileEnv,
    ) -> Vec<HostAction> {
        match command_id.as_str() {
            CMD_TOGGLE_BLOCKS => {
                let next = !self.shared.read().config.enabled;
                self.process_message_with_env(&CommandBlocksMessage::SetEnabled(next), env)
            }
            CMD_OPEN_SETTINGS => vec![HostAction::OpenSettingsTab(TAB_COMMAND_BLOCKS.to_string())],
            CMD_AUTO_CONFIGURE => {
                let mut actions = self
                    .process_message_with_env(&CommandBlocksMessage::AutoConfigureAllDetected, env);
                actions.push(HostAction::OpenSettingsTab(TAB_COMMAND_BLOCKS.to_string()));
                actions
            }
            _ => Vec::new(),
        }
    }
}

impl UiPlugin for CommandBlocksUiPlugin {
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
        HookFlags::ON_COMMAND_BLOCK | HookFlags::ON_SESSION_CLOSED | HookFlags::ON_LOCALE_CHANGED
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
        let mut guard = self.shared.write();
        if !guard.active {
            guard.activate_with(config);
        }
        vec![HostAction::NotifyPluginUi]
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        self.shared.write().deactivate();
        vec![HostAction::NotifyPluginUi]
    }

    fn handle_event(
        &mut self,
        event: &HostEvent,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        match event {
            HostEvent::CommandBlockUpdated {
                session_id,
                block_id,
                marker,
            } => {
                self.shared
                    .write()
                    .record_block_event(*session_id, *block_id, *marker);
                vec![HostAction::NotifyPluginUi]
            }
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
        self.dispatch_command(command_id)
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(action) = msg.downcast::<CommandBlocksMessage>() else {
            return Vec::new();
        };
        self.process_message(&action)
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_COMMAND_BLOCKS.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: i18n::CommandBlocksKey::TabTitle.key().to_string(),
            icon_path: Some(IconName::SquareTerminal.asset_path().to_string()),
            priority: 65,
        }]
    }

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        use i18n::CommandBlocksKey as K;
        vec![
            SettingsSearchItem::new(TAB_COMMAND_BLOCKS, K::SettingsEnabledTitle.key())
                .with_section(K::SettingsSectionGeneral.key())
                .with_keywords(["osc 133", "command blocks", "shell integration"]),
            SettingsSearchItem::new(TAB_COMMAND_BLOCKS, K::SettingsGutterTitle.key())
                .with_section(K::SettingsSectionGeneral.key()),
            SettingsSearchItem::new(TAB_COMMAND_BLOCKS, K::SettingsExitCodeTitle.key())
                .with_section(K::SettingsSectionGeneral.key()),
            SettingsSearchItem::new(TAB_COMMAND_BLOCKS, K::SettingsDurationTitle.key())
                .with_section(K::SettingsSectionGeneral.key()),
            SettingsSearchItem::new(TAB_COMMAND_BLOCKS, K::SettingsTimestampTitle.key())
                .with_section(K::SettingsSectionGeneral.key()),
            SettingsSearchItem::new(TAB_COMMAND_BLOCKS, K::SettingsCopyActionsTitle.key())
                .with_section(K::SettingsSectionGeneral.key()),
            SettingsSearchItem::new(TAB_COMMAND_BLOCKS, K::SettingsRunningTitle.key())
                .with_section(K::SettingsSectionGeneral.key()),
            SettingsSearchItem::new(TAB_COMMAND_BLOCKS, K::SettingsSectionShell.key())
                .with_keywords([
                    K::SettingsShellAutoCardTitle.key(),
                    K::SettingsShellAutoAll.key(),
                    K::SettingsShellAutoConfigure.key(),
                    "bash",
                    "zsh",
                    "fish",
                    "powershell",
                    "pwsh",
                    "osc133",
                ]),
        ]
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_COMMAND_BLOCKS {
            return None;
        }
        let snapshot = {
            let needs_scan = !self.shared.read().profiles_scanned;
            if needs_scan {
                let env = ShellProfileEnv::detect_host();
                let mut guard = self.shared.write();
                if !guard.profiles_scanned {
                    guard.refresh_profiles_with(&env);
                }
                guard.clone()
            } else {
                self.shared.read().clone()
            }
        };
        Some(settings_tab::render_settings_tab(&snapshot, view, sink))
    }

    fn render_pane_overlay(
        &self,
        ctx: &PaneOverlayContext<'_>,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        let guard = self.shared.read();
        if !guard.active || !guard.config.enabled || ctx.visible_blocks.is_empty() {
            return Vec::new();
        }
        overlay::render_command_blocks_overlay(&guard.config, ctx, view, sink)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{CommandBlockId, Locale, Osc133Marker, SessionId};
    use pawsh_plugin_api::PluginHost;
    use std::collections::HashSet;
    use std::path::PathBuf;

    #[test]
    fn i18n_en_and_zh_cn_bundles_have_exact_key_parity() {
        pawsh_core::assert_catalog_valid!(i18n::CommandBlocksKey);
        pawsh_core::assert_catalog_valid!(i18n::CommandBlocksCmdKey);

        let en_entries = i18n::BUNDLE_EN.collect_entries();
        let zh_entries = i18n::BUNDLE_ZH_CN.collect_entries();
        let en_keys: HashSet<&str> = en_entries.iter().map(|(k, _)| k.as_str()).collect();
        let zh_keys: HashSet<&str> = zh_entries.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(en_keys.len(), en_entries.len(), "duplicate EN keys");
        assert_eq!(zh_keys.len(), zh_entries.len(), "duplicate ZH keys");
        assert_eq!(en_keys, zh_keys, "EN and ZH-CN keys must match 1:1");
        for (_, v) in en_entries.iter().chain(zh_entries.iter()) {
            assert_ne!(v.trim(), "");
        }
        let cmd_en_entries = i18n::CMD_BUNDLE_EN.collect_entries();
        let cmd_zh_entries = i18n::CMD_BUNDLE_ZH_CN.collect_entries();
        let cmd_en: HashSet<&str> = cmd_en_entries.iter().map(|(k, _)| k.as_str()).collect();
        let cmd_zh: HashSet<&str> = cmd_zh_entries.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(cmd_en, cmd_zh, "CMD EN and ZH-CN keys must match 1:1");
    }

    #[test]
    fn duration_and_timestamp_formatters_cover_all_scales() {
        assert_eq!(pawsh_core::format_duration_ms(0), "0ms");
        assert_eq!(pawsh_core::format_duration_ms(12), "12ms");
        assert_eq!(pawsh_core::format_duration_ms(2_420), "2.4s");
        assert_eq!(pawsh_core::format_duration_ms(9_960), "10s");
        assert_eq!(pawsh_core::format_duration_ms(14_900), "15s");
        assert_eq!(pawsh_core::format_duration_ms(59_600), "1m 00s");
        assert_eq!(pawsh_core::format_duration_ms(65_000), "1m 05s");
        assert_eq!(pawsh_core::format_duration_ms(3_720_000), "1h 02m");

        // Live running elapsed duration stays on whole-second granularity across all scales.
        assert_eq!(format_running_duration_ms(0), "0s");
        assert_eq!(format_running_duration_ms(999), "0s");
        assert_eq!(format_running_duration_ms(1_000), "1s");
        assert_eq!(format_running_duration_ms(59_999), "59s");
        assert_eq!(format_running_duration_ms(60_000), "1m 00s");
        assert_eq!(format_running_duration_ms(124_500), "2m 04s");
        assert_eq!(format_running_duration_ms(3_600_000), "1h 00m 00s");
        assert_eq!(format_running_duration_ms(3_725_000), "1h 02m 05s");

        // 1970-01-01T13:05:09Z -> 13:05:09 UTC
        let unix_ms = (13 * 3600 + 5 * 60 + 9) * 1_000;
        assert_eq!(format_utc_hms(unix_ms), "13:05:09");

        // Timezone conversion (including UTC+8 and midnight wrap-around in both directions).
        let tz_utc_plus_8 = jiff::tz::TimeZone::fixed(jiff::tz::offset(8));
        let tz_utc_minus_5 = jiff::tz::TimeZone::fixed(jiff::tz::offset(-5));
        // 15:03:55 UTC -> 23:03:55 in UTC+8, 10:03:55 in UTC-5.
        let sample_ms = (15 * 3600 + 3 * 60 + 55) * 1_000;
        assert_eq!(format_hms_in_tz(sample_ms, &tz_utc_plus_8), "23:03:55");
        assert_eq!(format_hms_in_tz(sample_ms, &tz_utc_minus_5), "10:03:55");
        // Wrap forward past midnight: 22:30:10 UTC -> 06:30:10 UTC+8.
        let late_utc_ms = (22 * 3600 + 30 * 60 + 10) * 1_000;
        assert_eq!(format_hms_in_tz(late_utc_ms, &tz_utc_plus_8), "06:30:10");
        // Wrap backward past midnight: 01:15:20 UTC -> 20:15:20 UTC-5.
        let early_utc_ms = (86_400 + 3600 + 15 * 60 + 20) * 1_000;
        assert_eq!(format_hms_in_tz(early_utc_ms, &tz_utc_minus_5), "20:15:20");

        // Host local formatter agrees with system timezone and out-of-range falls back safely.
        let now_ms = pawsh_core::time::unix_epoch_ms();
        let expected_local = format_hms_in_tz(now_ms, &jiff::tz::TimeZone::system());
        assert_eq!(format_local_hms(now_ms), expected_local);
        assert_eq!(format_local_hms(u64::MAX), format_utc_hms(u64::MAX));

        // Exit code formatting keeps POSIX/small codes decimal and Windows HRESULT/NTSTATUS hex.
        assert_eq!(format_exit_code(0), "0");
        assert_eq!(format_exit_code(1), "1");
        assert_eq!(format_exit_code(127), "127");
        assert_eq!(format_exit_code(3010), "3010");
        assert_eq!(format_exit_code(-1), "-1");
        assert_eq!(format_exit_code(-15), "-15");
        assert_eq!(format_exit_code(-65_535), "-65535");
        assert_eq!(format_exit_code(-65_536), "0xFFFF0000");
        assert_eq!(format_exit_code(-1_978_335_188), "0x8A15002C");
        assert_eq!(format_exit_code(-1_073_741_510), "0xC000013A");
        assert_eq!(format_exit_code(-1_073_741_819), "0xC0000005");

        // Running ticker aligns 15ms past the next second boundary without drift.
        assert_eq!(
            overlay::next_elapsed_tick_delay(0),
            std::time::Duration::from_millis(1_015)
        );
        assert_eq!(
            overlay::next_elapsed_tick_delay(1_015),
            std::time::Duration::from_millis(1_000)
        );
        assert_eq!(
            overlay::next_elapsed_tick_delay(2_990),
            std::time::Duration::from_millis(25)
        );
    }

    #[test]
    fn config_roundtrips_and_shell_snippets_contain_osc133() {
        let cfg = CommandBlocksConfig {
            enabled: true,
            show_gutter: false,
            show_exit_code: true,
            show_duration: false,
            show_timestamp: false,
            show_copy_actions: true,
            show_running_indicator: false,
        };
        let toml_val = cfg.to_toml();
        assert_eq!(CommandBlocksConfig::from_toml(Some(&toml_val)), cfg);

        for shell in ShellKind::ALL {
            let snippet = shell.integration_snippet();
            assert!(snippet.contains("133;A"), "{} missing 133;A", shell.label());
            assert!(snippet.contains("133;C"), "{} missing 133;C", shell.label());
            assert!(snippet.contains("133;D"), "{} missing 133;D", shell.label());
            if shell != ShellKind::Fish {
                assert!(snippet.contains("133;B"), "{} missing 133;B", shell.label());
            }
        }

        // Bash snippet must preserve Bash 5.1+ array PROMPT_COMMAND, newline-join string
        // PROMPT_COMMAND (safe with `# comments` and trailing `&`), chain pre-existing DEBUG
        // traps, and guard against `set -u` / `set -e`.
        let bash = ShellKind::Bash.integration_snippet();
        assert!(bash.contains("declare -p PROMPT_COMMAND"));
        assert!(bash.contains(r#"${PROMPT_COMMAND[@]+"${PROMPT_COMMAND[@]}"}"#));
        assert!(bash.contains("__pawsh_orig_debug_trap"));
        assert!(bash.contains("return 0"));
        assert!(!bash.contains("PROMPT_COMMAND=\"__pawsh_precmd;"));
    }

    #[test]
    fn activate_skips_eager_profile_scan_and_auto_configure_messages_work() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let root = std::env::temp_dir().join(format!(
            "pawsh-cmd-blocks-lib-{}-{nanos}",
            std::process::id()
        ));
        let bin_dir = root.join("bin");
        let home_dir = root.join("home");
        std::fs::create_dir_all(&bin_dir).unwrap();
        std::fs::create_dir_all(&home_dir).unwrap();
        std::fs::write(bin_dir.join("bash"), "").unwrap();

        let env = ShellProfileEnv {
            home_dir: Some(home_dir.clone()),
            documents_dir: Some(root.join("docs")),
            xdg_config_home: None,
            zdotdir: None,
            path_dirs: vec![bin_dir],
            is_windows: false,
            program_files: None,
            program_files_x86: None,
            local_app_data: None,
            system_root: None,
        };

        let shared = Arc::new(RwLock::new(CommandBlocksState::default()));
        let mut domain = CommandBlocksPlugin {
            shared: Arc::clone(&shared),
        };
        let ui = CommandBlocksUiPlugin {
            shared: Arc::clone(&shared),
        };
        assert_eq!(
            ui.subscribed_events(),
            HookFlags::ON_COMMAND_BLOCK
                | HookFlags::ON_SESSION_CLOSED
                | HookFlags::ON_LOCALE_CHANGED
        );
        let tabs = ui.settings_tabs();
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].label, "command_blocks.tab.title");

        let mut host = PluginHost::new();
        host.register(Box::new(CommandBlocksPlugin {
            shared: Arc::clone(&shared),
        }))
        .unwrap();
        host.activate_configured(
            &pawsh_plugin_api::PluginsConfig::default(),
            &PathBuf::from("/tmp"),
        );

        // Zero eager disk I/O on construction/activation.
        assert!(!shared.read().profiles_scanned);
        assert_eq!(shared.read().profile_targets, [] as [ShellProfileTarget; 0]);
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_AUTO_CONFIGURE))
                .is_some()
        );

        // Refresh scans targets lazily.
        let actions =
            ui.process_message_with_env(&CommandBlocksMessage::RefreshShellProfiles, &env);
        assert!(matches!(actions.as_slice(), [HostAction::NotifyPluginUi]));
        assert!(shared.read().profiles_scanned);
        assert_eq!(shared.read().detected_summary(), (0, 1));

        // Command palette auto-configure installs Bash & opens Settings tab.
        let cmd_actions = ui.dispatch_command_with_env(&CommandId::from(CMD_AUTO_CONFIGURE), &env);
        assert_eq!(cmd_actions.len(), 2);
        assert!(matches!(cmd_actions[0], HostAction::NotifyPluginUi));
        assert!(matches!(
            &cmd_actions[1],
            HostAction::OpenSettingsTab(tab) if tab == TAB_COMMAND_BLOCKS
        ));
        assert_eq!(shared.read().detected_summary(), (1, 1));
        assert_eq!(
            shared.read().last_feedback.as_ref().map(|f| f.kind),
            Some(AutoConfigFeedbackKind::Success)
        );
        assert!(home_dir.join(".bashrc").is_file());

        // Per-shell remove cleans up the managed block.
        let rm_actions = ui.process_message_with_env(
            &CommandBlocksMessage::RemoveShellIntegration(ShellKind::Bash),
            &env,
        );
        assert!(matches!(
            rm_actions.as_slice(),
            [HostAction::NotifyPluginUi]
        ));
        assert_eq!(shared.read().detected_summary(), (0, 1));
        assert_eq!(
            shared.read().aggregate_shell_status(ShellKind::Bash),
            ProfileIntegrationStatus::NotConfigured
        );

        // OpenNewLocalTab closes settings and opens a local tab.
        let open_actions =
            ui.process_message_with_env(&CommandBlocksMessage::OpenNewLocalTab, &env);
        assert!(matches!(
            open_actions.as_slice(),
            [HostAction::CloseSettings, HostAction::OpenLocalTab]
        ));

        // Deactivate resets scanned cache and feedback.
        domain
            .deactivate(&mut PluginDeactivateContext {
                plugin_id: PluginId::from(PLUGIN_ID),
            })
            .unwrap();
        assert!(!shared.read().profiles_scanned);
        assert_eq!(shared.read().profile_targets, [] as [ShellProfileTarget; 0]);
        assert!(shared.read().last_feedback.is_none());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn lifecycle_registers_translations_hooks_commands_and_handles_messages() {
        let shared = Arc::new(RwLock::new(CommandBlocksState::default()));
        let domain = CommandBlocksPlugin {
            shared: Arc::clone(&shared),
        };
        let ui = CommandBlocksUiPlugin {
            shared: Arc::clone(&shared),
        };
        assert_eq!(
            ui.subscribed_events(),
            HookFlags::ON_COMMAND_BLOCK
                | HookFlags::ON_SESSION_CLOSED
                | HookFlags::ON_LOCALE_CHANGED
        );
        let tabs = ui.settings_tabs();
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].label, "command_blocks.tab.title");

        let mut host = PluginHost::new();
        let id = host.register(Box::new(domain)).unwrap();
        assert_eq!(id.as_str(), PLUGIN_ID);

        host.activate_configured(
            &pawsh_plugin_api::PluginsConfig::default(),
            &PathBuf::from("/tmp"),
        );
        assert!(host.is_active(&id));
        assert!(host.hook_mask().is_active(HookFlags::ON_COMMAND_BLOCK));
        assert!(host.hook_mask().is_active(HookFlags::ON_LOCALE_CHANGED));
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_TOGGLE_BLOCKS))
                .is_some()
        );

        // Translations resolve in both EN and ZH-CN
        assert_eq!(host.i18n().t("command_blocks.tab.title"), "Command Blocks");
        host.i18n().set_locale(Locale::ZhCn);
        assert_eq!(host.i18n().t("command_blocks.tab.title"), "命令块");

        // Block update event recorded cleanly
        let sid = SessionId::new();
        let bid = CommandBlockId(7);
        let actions = host.dispatch_host_event(&HostEvent::CommandBlockUpdated {
            session_id: sid,
            block_id: bid,
            marker: Osc133Marker::CommandFinished { exit_code: Some(0) },
        });
        assert_eq!(actions.len(), 1);
        assert_eq!(
            shared.read().latest_block_by_session.get(&sid),
            Some(&(bid, Osc133Marker::CommandFinished { exit_code: Some(0) }))
        );

        // Toggle command flips config and emits SavePluginConfig
        let toggle_actions = ui.dispatch_command(&CommandId::from(CMD_TOGGLE_BLOCKS));
        assert!(!shared.read().config.enabled);
        assert!(matches!(
            toggle_actions.first(),
            Some(HostAction::SavePluginConfig { .. })
        ));

        // Copy snippet writes to clipboard
        let copy_actions =
            ui.process_message(&CommandBlocksMessage::CopyShellSnippet(ShellKind::Zsh));
        assert!(matches!(
            copy_actions.first(),
            Some(HostAction::WriteClipboard(s)) if s.contains("133;C")
        ));

        // PowerShell snippet attaches PSConsoleHostReadLine lazily inside prompt so OSC 133;C fires
        // even when PSReadLine loads after initial `-Command` startup.
        let pwsh_snippet = ShellKind::PowerShell.integration_snippet();
        assert!(pwsh_snippet.contains("__pawshInstallReadLineHook"));
        assert!(pwsh_snippet.contains("if (-not $global:__pawshHasReadLineHook)"));

        // Deactivate purges commands, hooks, and translations
        host.deactivate_plugin(&id).unwrap();
        assert!(host.hook_mask().is_empty());
        assert_eq!(host.commands().all(), []);
        assert_eq!(
            host.i18n().t("command_blocks.tab.title"),
            "command_blocks.tab.title"
        );
    }
}
