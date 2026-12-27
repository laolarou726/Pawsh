//! Example 1: Rust WebAssembly (`wasm32-unknown-unknown`) plugin using `pawsh-plugin-sdk`.
//!
//! Demonstrates:
//! - `COMMAND_PALETTE`: registers `ext.uptime.reset` and `ext.uptime.summary`
//! - `STATUS_BAR`: live session + command counter pill with click command
//! - `SESSION_EVENTS`: reacts to `session_opened`, `session_closed`, and `command_finished`
//! - `DECLARATIVE_UI`: publishes a right-drawer dashboard panel rendered natively in GPUI

use pawsh_plugin_sdk::{
    CommandSpec, DeclarativeNode, DeclarativePanel, ListItem, LogLevel, PanelPlacement,
    PawshGuestPlugin, SessionEvent, StatusAlign, StatusSegment, Tone, export_plugin, log,
    on_session_event, register_command, set_declarative_panel, set_status_segment,
};

#[derive(Default)]
struct UptimeStatsPlugin {
    active_sessions: u32,
    total_opened: u32,
    commands_completed: u32,
    failed_commands: u32,
    recent_commands: Vec<String>,
}

impl UptimeStatsPlugin {
    fn build_panel(&self) -> DeclarativePanel {
        let items: Vec<ListItem> = self
            .recent_commands
            .iter()
            .rev()
            .take(8)
            .enumerate()
            .map(|(i, cmd)| ListItem::new(format!("cmd-{i}"), cmd.clone()))
            .collect();

        DeclarativePanel::new("uptime_stats", "Session Uptime & Activity")
            .subtitle("Powered by Rust + wasmi ABI v2")
            .placement(PanelPlacement::RightDrawer)
            .push(DeclarativeNode::row(vec![
                DeclarativeNode::badge(
                    format!("Active: {}", self.active_sessions),
                    Tone::Success,
                ),
                DeclarativeNode::badge(
                    format!("Commands: {}", self.commands_completed),
                    Tone::Accent,
                ),
                DeclarativeNode::badge(
                    format!("Failed: {}", self.failed_commands),
                    if self.failed_commands > 0 {
                        Tone::Danger
                    } else {
                        Tone::Neutral
                    },
                ),
            ]))
            .push(DeclarativeNode::Divider)
            .push(DeclarativeNode::heading("Recent Completed Commands"))
            .push(DeclarativeNode::List {
                id: "recent_cmds".to_string(),
                items,
                empty_text: Some("Run a command in any terminal tab to populate stats.".to_string()),
            })
            .push(DeclarativeNode::button(
                "reset_btn",
                "Reset Counters",
                "ext.uptime.reset",
            ))
    }

    fn sync_ui(&self) {
        let tone = if self.failed_commands > 0 {
            Tone::Warning
        } else {
            Tone::Success
        };
        let _ = set_status_segment(
            &StatusSegment::new(
                "rust_wasm_uptime",
                format!(
                    "S:{} · Cmd:{}",
                    self.active_sessions, self.commands_completed
                ),
            )
            .align(StatusAlign::Right)
            .tone(tone)
            .icon("activity")
            .tooltip(format!(
                "Opened: {} · Completed: {} · Failed: {}",
                self.total_opened, self.commands_completed, self.failed_commands
            ))
            .click_command("ext.uptime.summary"),
        );
        let _ = set_declarative_panel(&self.build_panel());
    }
}

impl PawshGuestPlugin for UptimeStatsPlugin {
    fn init(&mut self) -> Result<(), String> {
        log(LogLevel::Info, "Rust WASM Session Uptime plugin initialized");
        register_command(
            &CommandSpec::new("ext.uptime.summary", "Session Uptime: Show Summary")
                .description("Return active session and command counters as JSON")
                .category("External"),
        )
        .map_err(|e| e.to_string())?;
        register_command(
            &CommandSpec::new("ext.uptime.reset", "Session Uptime: Reset Counters")
                .description("Reset completed and failed command counters")
                .category("External"),
        )
        .map_err(|e| e.to_string())?;

        for ev in ["session_opened", "session_closed", "command_finished"] {
            on_session_event(ev, "pawsh_handle_event").map_err(|e| e.to_string())?;
        }
        self.sync_ui();
        Ok(())
    }

    fn handle_event(&mut self, event: SessionEvent) -> Result<(), String> {
        match event.event.as_str() {
            "session_opened" => {
                self.active_sessions = self.active_sessions.saturating_add(1);
                self.total_opened = self.total_opened.saturating_add(1);
            }
            "session_closed" => {
                self.active_sessions = self.active_sessions.saturating_sub(1);
            }
            "command_finished" => {
                self.commands_completed = self.commands_completed.saturating_add(1);
                if event.exit_code.is_some_and(|code| code != 0) {
                    self.failed_commands = self.failed_commands.saturating_add(1);
                }
                if let Some(cmd) = event.command.filter(|s| !s.trim().is_empty()) {
                    if self.recent_commands.len() >= 16 {
                        self.recent_commands.remove(0);
                    }
                    self.recent_commands.push(cmd);
                }
            }
            _ => {}
        }
        self.sync_ui();
        Ok(())
    }

    fn handle_command(
        &mut self,
        command_id: &str,
        _args_json: &str,
    ) -> Result<Option<String>, String> {
        match command_id {
            "ext.uptime.reset" => {
                self.commands_completed = 0;
                self.failed_commands = 0;
                self.recent_commands.clear();
                self.sync_ui();
                Ok(Some(r#"{"reset":true}"#.to_string()))
            }
            "ext.uptime.summary" => Ok(Some(format!(
                r#"{{"active_sessions":{},"total_opened":{},"commands_completed":{},"failed_commands":{}}}"#,
                self.active_sessions,
                self.total_opened,
                self.commands_completed,
                self.failed_commands
            ))),
            _ => Ok(None),
        }
    }

    fn render_panel(&mut self, _panel_id: &str) -> Result<Option<DeclarativePanel>, String> {
        Ok(Some(self.build_panel()))
    }
}

export_plugin!(UptimeStatsPlugin);
