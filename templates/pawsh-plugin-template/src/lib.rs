//! Starter WebAssembly external plugin generated from `pawsh-plugin-template`.

use pawsh_plugin_sdk::{
    CommandSpec, DeclarativeNode, DeclarativePanel, LogLevel, PanelPlacement, PawshGuestPlugin,
    SessionEvent, StatusAlign, StatusSegment, Tone, export_plugin, log, on_session_event,
    register_command, set_declarative_panel, set_status_segment,
};

#[derive(Default)]
struct StarterPlugin {
    session_events_seen: u64,
    last_label: String,
}

impl StarterPlugin {
    fn publish_ui(&self) {
        let label = if self.last_label.is_empty() {
            "Ready"
        } else {
            self.last_label.as_str()
        };
        let _ = set_status_segment(
            &StatusSegment::new("starter_badge", format!("{{plugin_name}}: {label}"))
                .align(StatusAlign::Right)
                .tone(Tone::Accent)
                .tooltip("Click to refresh {{plugin_name}}")
                .click_command("{{plugin_id}}.refresh"),
        );

        let panel = DeclarativePanel::new("starter_panel", "{{plugin_name}}")
            .subtitle("{{description}}")
            .placement(PanelPlacement::RightDrawer)
            .push(DeclarativeNode::heading("Plugin Status"))
            .push(DeclarativeNode::row(vec![
                DeclarativeNode::badge("WASM ABI v2", Tone::Success),
                DeclarativeNode::badge(format!("Events: {}", self.session_events_seen), Tone::Accent),
            ]))
            .push(DeclarativeNode::text(format!("Last session: {label}")))
            .push(DeclarativeNode::button(
                "btn_refresh",
                "Refresh",
                "{{plugin_id}}.refresh",
            ));
        let _ = set_declarative_panel(&panel);
    }
}

impl PawshGuestPlugin for StarterPlugin {
    fn init(&mut self) -> Result<(), String> {
        log(LogLevel::Info, "{{plugin_name}} activated");
        register_command(
            &CommandSpec::new("{{plugin_id}}.refresh", "{{plugin_name}}: Refresh")
                .description("Refresh status badge and panel"),
        )
        .map_err(|e| e.to_string())?;
        on_session_event("session_opened", "pawsh_handle_event").map_err(|e| e.to_string())?;
        on_session_event("session_focused", "pawsh_handle_event").map_err(|e| e.to_string())?;
        self.publish_ui();
        Ok(())
    }

    fn handle_event(&mut self, event: SessionEvent) -> Result<(), String> {
        self.session_events_seen += 1;
        if let Some(label) = event.label.or(event.title) {
            self.last_label = label;
        }
        self.publish_ui();
        Ok(())
    }

    fn handle_command(
        &mut self,
        command_id: &str,
        _args_json: &str,
    ) -> Result<Option<String>, String> {
        if command_id == "{{plugin_id}}.refresh" {
            self.publish_ui();
            return Ok(Some(
                serde_json::json!({
                    "ok": true,
                    "events": self.session_events_seen,
                })
                .to_string(),
            ));
        }
        Ok(None)
    }
}

export_plugin!(StarterPlugin);
