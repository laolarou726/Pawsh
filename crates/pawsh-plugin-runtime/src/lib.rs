//! Pure-Rust Sandboxed External Third-Party Plugin Runtime (Layer 2) for Pawsh.
//!
//! Dynamically loads external plugins from `<config_dir>/plugins/external/<plugin_dir>/`
//! containing a `plugin.toml` manifest (`api_version = 2`, `min_pawsh_version`, optional
//! Ed25519 signature, explicit capabilities & domain/path allow-lists) alongside either:
//! - a WebAssembly (`.wasm`) binary executed by pure-Rust full-spec **`wasmi`** ([`wasm_vm`])
//!   with fuel metering and `StoreLimits` memory/table caps, OR
//! - a Lua (`.lua`) script executed by our modular pure-Rust fuel-metered Lua VM ([`lua_vm`]).
//!
//! Zero C / CMake / OpenSSL dependencies: enforces [`ExternalCapabilities`] on every host API
//! call, isolates traps/fuel-exhaustion/panics per plugin, provides real sandboxed `NETWORK_IO`
//! & `FILESYSTEM_READ`, validates declarative GPUI panels, verifies Ed25519 signatures, and
//! powers the Preferences -> Plugins External Plugin Browser.

pub mod api;
pub mod capabilities_io;
pub mod declarative_ui;
pub mod host;
pub mod host_bridge;
pub mod installer;
pub mod loader;
pub mod lua_vm;
pub mod manifest;
pub mod permissions;
pub mod wasm_vm;

pub use api::{
    ExternalCommandRegistration, ExternalHighlightRule, ExternalKeybindingRegistration,
    ExternalLogEntry, ExternalPluginContributions, ExternalQuickConnectItem, ExternalSessionHook,
    ExternalSettingDef, ExternalSettingKind, ExternalStatusAlign, ExternalStatusSegment,
    ExternalToast, ExternalTone, HighlightRuleInput, PluginHostBridge, RuntimeError,
    StatusSegmentInput,
};
pub use capabilities_io::{
    ExternalFsReadResponse, ExternalHttpRequest, ExternalHttpResponse, ExternalScrollbackRequest,
    ExternalScrollbackResponse, ExternalSessionInfo, ExternalTerminalWriteRequest,
    MAX_FS_READ_BYTES, MAX_NETWORK_RESPONSE_BYTES, MAX_TERMINAL_READ_LINES,
    MAX_TERMINAL_WRITE_BYTES, NETWORK_IO_TIMEOUT, TerminalBridge, ensure_rustls_ring_provider,
    execute_sandboxed_fs_read, execute_sandboxed_http_async, execute_sandboxed_http_blocking,
    validate_sandboxed_url,
};
pub use declarative_ui::{
    DeclarativeFormField, DeclarativeFormFieldKind, DeclarativeListItem, DeclarativeNode,
    DeclarativePanel, DeclarativePlacement, MAX_DECLARATIVE_TEXT_BYTES, MAX_DECLARATIVE_UI_DEPTH,
    MAX_DECLARATIVE_UI_NODES, validate_declarative_panel,
};
pub use host::{ExternalLoadOutcome, ExternalPluginDescriptor, ExternalPluginHost};
pub use host_bridge::{
    ExternalPluginBridgePlugin, ExternalQuickConnectProvider, ExternalRowHighlighter,
};
pub use installer::{
    DEFAULT_PLUGIN_INDEX_URL, MAX_PLUGIN_ARCHIVE_BYTES, MAX_PLUGIN_ARCHIVE_ENTRIES,
    MAX_PLUGIN_UNPACKED_BYTES, PluginIndexDocument, PluginIndexEntry, StagedPluginPackage,
    commit_staged_plugin, fetch_plugin_index, stage_plugin_from_local_path, stage_plugin_from_url,
    uninstall_external_plugin,
};
pub use loader::{
    EXTERNAL_PLUGINS_REL_DIR, ExternalPluginWatchState, ExternalPluginWatcherHandle,
    ExternalReloadEvent, ExternalWatchOptions, PLUGIN_MANIFEST_FILENAME, PluginDirFingerprint,
    discover_external_plugin_dirs, external_plugins_dir, fingerprint_plugin_dir,
};
pub use lua_vm::{LuaKey, LuaTable, LuaValue, LuaVm};
pub use manifest::{
    CURRENT_PAWSH_VERSION, CURRENT_PLUGIN_API_VERSION, DEFAULT_MAX_CALL_DEPTH, DEFAULT_MAX_FUEL,
    DEFAULT_MAX_MEMORY_PAGES, DEFAULT_MAX_TABLE_ELEMENTS, ExternalPluginManifest,
    ExternalRuntimeKind, MIN_SUPPORTED_PLUGIN_API_VERSION, ManifestPermissions, SandboxLimits,
    ValidatedExternalManifest, parse_capability_name,
};
pub use permissions::{
    CapabilityRisk, EXTERNAL_PERMISSIONS_FILENAME, ExternalCapabilities, ExternalCapabilityKind,
    PLUGIN_SIGNATURE_FILENAME, PluginPermissionGrant, PluginPermissionStore, PluginSignatureSpec,
    PluginSigningInput, SignatureStatus, TrustedKeyring, canonicalize_and_verify_jail,
    compute_plugin_signing_digest, compute_plugin_signing_digest_for_manifest,
    domain_matches_pattern, expand_user_path, is_domain_approved, load_detached_signature,
    sign_plugin_digest_with_seed, validate_domain_pattern, verify_plugin_signature,
};
pub use wasm_vm::{
    ExportKind, FuncType, ValType, WASM_PAGE_SIZE, WasmBinaryBuilder, WasmInstance, WasmModule,
    WasmVal, encode_i32, encode_u32,
};

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{PluginId, SessionId, SessionTarget};
    use pawsh_plugin_api::{CommandId, HostEvent, PluginHost, PluginState, PluginsConfig};
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    fn make_temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "pawsh-ext-runtime-{label}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn build_demo_wasm_bytes() -> Vec<u8> {
        let mut b = WasmBinaryBuilder::new();
        let ty_ptr_len = b.add_type(vec![ValType::I32, ValType::I32], vec![ValType::I32]);
        let ty_log = b.add_type(
            vec![ValType::I32, ValType::I32, ValType::I32],
            vec![ValType::I32],
        );
        let ty_void_i32 = b.add_type(vec![], vec![ValType::I32]);

        let imp_log = b.add_func_import("pawsh", "log", ty_log);
        let imp_cmd = b.add_func_import("pawsh", "register_command", ty_ptr_len);
        let imp_kb = b.add_func_import("pawsh", "register_keybinding", ty_ptr_len);
        let imp_seg = b.add_func_import("pawsh", "set_status_segment", ty_ptr_len);
        let imp_hl = b.add_func_import("pawsh", "add_highlight_rule", ty_ptr_len);
        let imp_qc = b.add_func_import("pawsh", "register_quick_connect", ty_ptr_len);
        let imp_toast = b.add_func_import("pawsh", "emit_toast", ty_ptr_len);
        let imp_read_ev = b.add_func_import("pawsh", "read_event_json", ty_ptr_len);
        let imp_write_res = b.add_func_import("pawsh", "write_result_json", ty_ptr_len);

        b.set_memory(1, Some(4));
        b.export_memory("memory");

        let (log_p, log_l) = b.add_data(32, b"wasm loaded");
        let (cmd_p, cmd_l) = b.add_data(
            64,
            br#"{"id":"ext.wasm.echo","title":"WASM Echo","handler":"handle_echo"}"#,
        );
        let (kb_p, kb_l) = b.add_data(
            192,
            br#"{"command_id":"ext.wasm.echo","macos":"cmd-alt-8","other":"ctrl-alt-8"}"#,
        );
        let (seg_p, seg_l) = b.add_data(
            320,
            br#"{"id":"wasm_seg","text":"WASM Ready","align":"left","tone":"success"}"#,
        );
        let (hl_p, hl_l) = b.add_data(
            448,
            br##"{"id":"wasm_err","pattern":"FATAL","fg":"#ff4444","bold":true,"priority":5}"##,
        );
        let (qc_p, qc_l) = b.add_data(
            576,
            br#"{"id":"wasm_qc","title":"WASM Shell","subtitle":"wasm quick target","transport_id":"local"}"#,
        );
        let (toast_p, toast_l) = b.add_data(
            720,
            br#"{"tone":"accent","title":"WASM","message":"Ready to roll"}"#,
        );

        let mut act = Vec::new();
        act.push(0x41);
        encode_i32(2, &mut act);
        act.push(0x41);
        encode_i32(log_p, &mut act);
        act.push(0x41);
        encode_i32(log_l, &mut act);
        act.push(0x10);
        encode_u32(imp_log, &mut act);
        act.push(0x1A);

        for (imp, ptr, len) in [
            (imp_cmd, cmd_p, cmd_l),
            (imp_kb, kb_p, kb_l),
            (imp_seg, seg_p, seg_l),
            (imp_hl, hl_p, hl_l),
            (imp_qc, qc_p, qc_l),
            (imp_toast, toast_p, toast_l),
        ] {
            act.push(0x41);
            encode_i32(ptr, &mut act);
            act.push(0x41);
            encode_i32(len, &mut act);
            act.push(0x10);
            encode_u32(imp, &mut act);
            act.push(0x1A);
        }
        act.push(0x41);
        encode_i32(0, &mut act);
        let fn_act = b.add_function(ty_void_i32, vec![], act);
        b.export_func("activate", fn_act);

        let mut echo = Vec::new();
        echo.push(0x41);
        encode_i32(1024, &mut echo);
        echo.push(0x41);
        encode_i32(512, &mut echo);
        echo.push(0x10);
        encode_u32(imp_read_ev, &mut echo);
        echo.push(0x21);
        encode_u32(0, &mut echo);
        echo.push(0x41);
        encode_i32(1024, &mut echo);
        echo.push(0x20);
        encode_u32(0, &mut echo);
        echo.push(0x10);
        encode_u32(imp_write_res, &mut echo);

        let fn_echo = b.add_function(ty_void_i32, vec![(1, ValType::I32)], echo);
        b.export_func("handle_echo", fn_echo);

        b.finish()
    }

    struct MockTerminalBridge {
        protected_env: bool,
        written: parking_lot::Mutex<Vec<String>>,
    }

    impl TerminalBridge for MockTerminalBridge {
        fn read_scrollback(
            &self,
            session_id: Option<&str>,
            max_lines: usize,
        ) -> Result<ExternalScrollbackResponse, RuntimeError> {
            let mut lines = vec![
                "$ echo hello".to_string(),
                "hello".to_string(),
                "token=[REDACTED]".to_string(),
            ];
            lines.truncate(max_lines);
            Ok(ExternalScrollbackResponse {
                session_id: session_id.map(ToString::to_string),
                lines,
            })
        }

        fn write_text(&self, _session_id: Option<&str>, text: &str) -> Result<(), RuntimeError> {
            if self.protected_env {
                return Err(RuntimeError::TerminalDenied {
                    plugin_id: PluginId::from("external"),
                    reason: "cannot write to PROD env-isolated session".to_string(),
                });
            }
            self.written.lock().push(text.to_string());
            Ok(())
        }

        fn active_session_info(&self) -> Option<ExternalSessionInfo> {
            Some(ExternalSessionInfo {
                session_id: "sess-1".to_string(),
                title: "Local Shell".to_string(),
                transport_id: "local".to_string(),
                cwd: Some("/tmp".to_string()),
                env_tag: self.protected_env.then(|| "PROD".to_string()),
            })
        }
    }

    #[test]
    fn end_to_end_wasmi_and_lua_plugins_load_execute_highlight_and_bridge_to_plugin_host() {
        let root = make_temp_dir("e2e");
        let ext_root = external_plugins_dir(&root);

        let wasm_dir = ext_root.join("demo-wasm");
        std::fs::create_dir_all(&wasm_dir).unwrap();
        std::fs::write(
            wasm_dir.join("plugin.toml"),
            r#"
id = "com.example.demo_wasm"
name = "Demo WASM"
version = "0.1.0"
api_version = 2
min_pawsh_version = "1.10.0"
description = "End-to-end wasmi WASM plugin"
author = "Pawsh Test"
entry = "plugin.wasm"
capabilities = ["COMMAND_PALETTE", "KEYBINDINGS", "STATUS_BAR", "ROW_HIGHLIGHTER", "QUICK_CONNECT", "OVERLAY_UI"]
"#,
        )
        .unwrap();
        std::fs::write(wasm_dir.join("plugin.wasm"), build_demo_wasm_bytes()).unwrap();

        let lua_dir = ext_root.join("demo-lua");
        std::fs::create_dir_all(&lua_dir).unwrap();
        std::fs::write(
            lua_dir.join("plugin.toml"),
            r#"
id = "com.example.demo_lua"
name = "Demo Lua"
version = "0.2.0"
api_version = 2
min_pawsh_version = "1.10.0"
description = "End-to-end Lua plugin"
author = "Pawsh Test"
entry = "init.lua"
capabilities = ["COMMAND_PALETTE", "KEYBINDINGS", "STATUS_BAR", "ROW_HIGHLIGHTER", "QUICK_CONNECT", "SESSION_EVENTS", "SETTINGS_UI", "DECLARATIVE_UI"]
"#,
        )
        .unwrap();
        std::fs::write(
            lua_dir.join("init.lua"),
            r##"
pawsh.register_command({
    id = "ext.lua.ping",
    title = "Lua Ping",
    handler = function(args)
        return { pong = true, from = args.who }
    end,
})
pawsh.register_keybinding("ext.lua.ping", "cmd-alt-7", "ctrl-alt-7")
pawsh.set_status_segment({ id = "lua_status", text = "Lua Active", align = "right", tone = "accent" })
pawsh.add_highlight_rule({ id = "lua_warn", pattern = "WARN", fg = "#facc15", bold = true })
pawsh.register_quick_connect({ id = "lua_qc", title = "Lua Target", subtitle = "sandbox", transport_id = "local" })
pawsh.define_setting({ key = "enabled_mode", label = "Mode", type = "select", default = "fast", options = { "fast", "safe" } })
pawsh.set_panel({
    id = "lua_drawer",
    title = "Lua Drawer",
    placement = "right_drawer",
    nodes = { { kind = "text", text = "Ready" } },
})
pawsh.on_session_event("session_opened", function(ev)
    pawsh.set_status_segment("lua_status", "Session:" .. ev.label, { align = "right", tone = "success" })
end)
"##,
        )
        .unwrap();

        let ext_host = ExternalPluginHost::for_config_dir(&root);
        let mut core_host = PluginHost::new();
        let bridge_id = core_host.register(ext_host.as_pawsh_plugin()).unwrap();
        core_host
            .activate_plugin(&bridge_id, &PluginsConfig::default(), &root)
            .unwrap();

        assert_eq!(ext_host.descriptors().len(), 2);
        assert!(
            core_host
                .commands()
                .get(&CommandId::from("ext.wasm.echo"))
                .is_some()
        );
        assert!(
            core_host
                .commands()
                .get(&CommandId::from("ext.lua.ping"))
                .is_some()
        );
        assert_eq!(ext_host.status_segments().len(), 2);
        assert_eq!(ext_host.declarative_panels().len(), 1);
        assert_eq!(ext_host.toasts().len(), 1);
        assert_eq!(ext_host.settings_schemas().len(), 1);

        let qc_count = core_host
            .quick_connect_providers()
            .iter()
            .flat_map(|p| p.search_entries(""))
            .count();
        assert_eq!(qc_count, 2);

        let hl = ext_host.row_highlighter();
        assert!(hl.is_enabled());
        let mut spans = Vec::new();
        hl.highlight_row("FATAL and WARN line", None, &mut spans);
        assert_eq!(spans.len(), 2);

        let wasm_out = ext_host
            .invoke_command(&CommandId::from("ext.wasm.echo"), r#"{"msg":"hi"}"#)
            .unwrap();
        assert_eq!(wasm_out.as_deref(), Some(r#"{"msg":"hi"}"#));

        let lua_out = ext_host
            .invoke_command(&CommandId::from("ext.lua.ping"), r#"{"who":"pawsh"}"#)
            .unwrap()
            .unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&lua_out).unwrap();
        assert_eq!(parsed["pong"], serde_json::json!(true));
        assert_eq!(parsed["from"], serde_json::json!("pawsh"));

        let _ = core_host.dispatch_host_event(&HostEvent::SessionOpened {
            session_id: SessionId::new(),
            target: SessionTarget::local_default(),
        });
        let seg = ext_host
            .status_segments()
            .into_iter()
            .find(|s| s.id == "lua_status")
            .unwrap();
        assert_eq!(seg.text, "Session:Local Shell");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn capability_grant_vs_denial_for_all_7_capabilities_and_live_permission_toggle() {
        let root = make_temp_dir("caps-7");
        let ext_root = external_plugins_dir(&root);
        let data_dir = root.join("readable");
        std::fs::create_dir_all(&data_dir).unwrap();
        let sample_file = data_dir.join("note.txt");
        std::fs::write(&sample_file, "pawsh-file-content").unwrap();

        let pdir = ext_root.join("cap-probe");
        std::fs::create_dir_all(&pdir).unwrap();
        std::fs::write(
            pdir.join("plugin.toml"),
            format!(
                r#"
id = "com.example.cap_probe"
name = "Cap Probe"
version = "1.0.0"
api_version = 2
entry = "init.lua"
capabilities = [
    "COMMAND_PALETTE",
    "STATUS_BAR",
    "SESSION_EVENTS",
    "DECLARATIVE_UI",
    "TERMINAL_READ",
    "TERMINAL_WRITE",
    "FILESYSTEM_READ",
    "NETWORK_IO",
]
[permissions]
allowed_domains = ["api.github.com"]
allowed_paths = ["{}"]
"#,
                data_dir.to_string_lossy().replace('\\', "\\\\")
            ),
        )
        .unwrap();
        std::fs::write(
            pdir.join("init.lua"),
            format!(
                r#"
pawsh.register_command({{
    id = "probe.read_term",
    title = "Read Term",
    handler = function() return pawsh.terminal_read(2) end,
}})
pawsh.register_command({{
    id = "probe.write_term",
    title = "Write Term",
    handler = function() pawsh.terminal_write("echo ok\n"); return "written" end,
}})
pawsh.register_command({{
    id = "probe.read_fs",
    title = "Read FS",
    handler = function() return pawsh.fs_read("{}") end,
}})
pawsh.register_command({{
    id = "probe.net_denied",
    title = "Net Denied",
    handler = function() return pawsh.http_request({{ url = "https://evil.example/x" }}) end,
}})
"#,
                sample_file.to_string_lossy().replace('\\', "\\\\")
            ),
        )
        .unwrap();

        let term_bridge = Arc::new(MockTerminalBridge {
            protected_env: false,
            written: parking_lot::Mutex::new(Vec::new()),
        });
        let host = ExternalPluginHost::for_config_dir(&root);
        let term_bridge_arc: Arc<dyn TerminalBridge> =
            Arc::clone(&term_bridge) as Arc<dyn TerminalBridge>;
        host.attach_terminal_bridge(&term_bridge_arc);
        let _ = host.load_all();

        let pid = PluginId::from("com.example.cap_probe");
        assert_eq!(host.state_of(&pid), Some(PluginState::Active));

        // TERMINAL_READ granted -> returns 2 lines
        let read_out = host
            .invoke_command(&CommandId::from("probe.read_term"), "{}")
            .unwrap()
            .unwrap();
        assert!(read_out.contains("$ echo hello"));

        // TERMINAL_WRITE granted -> writes to bridge
        let _ = host
            .invoke_command(&CommandId::from("probe.write_term"), "{}")
            .unwrap();
        assert_eq!(term_bridge.written.lock().as_slice(), ["echo ok\n"]);

        // FILESYSTEM_READ granted -> reads file inside jail
        let fs_out = host
            .invoke_command(&CommandId::from("probe.read_fs"), "{}")
            .unwrap()
            .unwrap();
        assert!(fs_out.contains("pawsh-file-content"));

        // Live revoke TERMINAL_WRITE -> immediately denies subsequent call!
        host.set_plugin_capability(&pid, ExternalCapabilities::TERMINAL_WRITE, false)
            .unwrap();
        let revoked_err = host
            .invoke_command(&CommandId::from("probe.write_term"), "{}")
            .unwrap_err();
        assert!(matches!(
            revoked_err,
            RuntimeError::CapabilityDenied {
                capability: "TERMINAL_WRITE",
                ..
            }
        ));

        // Re-granting live reloads cleanly and restores active state
        host.set_plugin_capability(&pid, ExternalCapabilities::TERMINAL_WRITE, true)
            .unwrap();
        assert_eq!(host.state_of(&pid), Some(PluginState::Active));

        // NETWORK_IO to unapproved domain is strictly denied
        let net_err = host
            .invoke_command(&CommandId::from("probe.net_denied"), "{}")
            .unwrap_err();
        assert!(matches!(net_err, RuntimeError::NetworkDenied { .. }));

        // Protected PROD bridge refuses TERMINAL_WRITE even when capability is granted
        let prod_bridge: Arc<dyn TerminalBridge> = Arc::new(MockTerminalBridge {
            protected_env: true,
            written: parking_lot::Mutex::new(Vec::new()),
        });
        host.attach_terminal_bridge(&prod_bridge);
        let _ = host.reload_plugin_dir(&pdir).unwrap();
        let prod_err = host
            .invoke_command(&CommandId::from("probe.write_term"), "{}")
            .unwrap_err();
        assert!(matches!(prod_err, RuntimeError::TerminalDenied { .. }));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sdk_declarative_panel_json_matches_runtime_schema_100_percent() {
        let sdk_panel = pawsh_plugin_sdk::DeclarativePanel::new("sdk_p1", "SDK Panel")
            .subtitle("From SDK")
            .placement(pawsh_plugin_sdk::PanelPlacement::RightDrawer)
            .push(pawsh_plugin_sdk::DeclarativeNode::heading("Metrics"))
            .push(pawsh_plugin_sdk::DeclarativeNode::badge(
                "Healthy",
                pawsh_plugin_sdk::Tone::Success,
            ))
            .push(pawsh_plugin_sdk::DeclarativeNode::button(
                "btn1",
                "Run",
                "ext.sdk.run",
            ));
        let json = serde_json::to_string(&sdk_panel).unwrap();
        let rt_panel: DeclarativePanel = serde_json::from_str(&json).unwrap();
        validate_declarative_panel(&rt_panel).unwrap();
        assert_eq!(rt_panel.id, "sdk_p1");
        assert_eq!(rt_panel.nodes.len(), 3);
    }

    #[test]
    fn live_hot_reload_updates_modified_lua_plugin_and_unloads_deleted_plugin() {
        let root = make_temp_dir("hot-reload");
        let ext_root = external_plugins_dir(&root);
        let plugin_dir = ext_root.join("live-lua");
        std::fs::create_dir_all(&plugin_dir).unwrap();
        std::fs::write(
            plugin_dir.join("plugin.toml"),
            r#"
id = "com.example.live"
name = "Live Lua"
version = "1.0.0"
api_version = 2
entry = "init.lua"
capabilities = ["COMMANDS", "STATUS_BAR"]
"#,
        )
        .unwrap();
        std::fs::write(
            plugin_dir.join("init.lua"),
            r#"
pawsh.register_command({ id = "live.cmd", title = "V1 Command" })
pawsh.set_status_segment({ id = "live_seg", text = "Version 1" })
"#,
        )
        .unwrap();

        let host = ExternalPluginHost::with_watch_options(
            ext_root.clone(),
            ExternalWatchOptions {
                poll_interval: Duration::from_millis(10),
                debounce: Duration::from_millis(50),
            },
        );
        let _ = host.load_all();
        assert_eq!(host.status_segments()[0].text, "Version 1");
        assert_eq!(host.command_specs()[0].title, "V1 Command");

        let mut watcher = ExternalPluginWatchState::new(
            ext_root,
            ExternalWatchOptions {
                poll_interval: Duration::from_millis(10),
                debounce: Duration::from_millis(50),
            },
        );

        std::fs::write(
            plugin_dir.join("init.lua"),
            r#"
pawsh.register_command({ id = "live.cmd", title = "V2 Command" })
pawsh.set_status_segment({ id = "live_seg", text = "Version 2" })
"#,
        )
        .unwrap();

        let t0 = Instant::now();
        assert_eq!(watcher.poll_once(t0).len(), 0);
        let events = watcher.poll_once(t0 + Duration::from_millis(80));
        assert_eq!(
            events,
            vec![ExternalReloadEvent::Modified(plugin_dir.clone())]
        );

        let outcomes = host.apply_watch_events(&events);
        assert_eq!(
            outcomes,
            vec![ExternalLoadOutcome::Reloaded(PluginId::from(
                "com.example.live"
            ))]
        );
        assert_eq!(host.status_segments()[0].text, "Version 2");

        std::fs::remove_dir_all(&plugin_dir).unwrap();
        let t1 = t0 + Duration::from_millis(200);
        assert_eq!(watcher.poll_once(t1).len(), 0);
        let del_events = watcher.poll_once(t1 + Duration::from_millis(80));
        assert_eq!(del_events, vec![ExternalReloadEvent::Removed(plugin_dir)]);
        let del_outcomes = host.apply_watch_events(&del_events);
        assert_eq!(
            del_outcomes,
            vec![ExternalLoadOutcome::Unloaded(PluginId::from(
                "com.example.live"
            ))]
        );
        assert_eq!(host.status_segments().len(), 0);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn external_host_fast_paths_empty_hooks_and_purges_dynamic_i18n_on_reload_and_unload() {
        let root = make_temp_dir("fastpath-i18n");
        let ext_root = external_plugins_dir(&root);
        let plugin_dir = ext_root.join("i18n-lua");
        std::fs::create_dir_all(&plugin_dir).unwrap();
        std::fs::write(
            plugin_dir.join("plugin.toml"),
            r#"
id = "com.example.i18n_ext"
name = "i18n Ext"
version = "1.0.0"
api_version = 2
entry = "init.lua"
capabilities = ["SESSION_EVENTS"]
"#,
        )
        .unwrap();
        std::fs::write(
            plugin_dir.join("init.lua"),
            r#"
pawsh.i18n_register("en", "ext_i18n", { banner = "V1 Banner" })
pawsh.i18n_register("zh-CN", "ext_i18n", { banner = "V1 横幅" })
pawsh.on_session_event("session_bell", function(ev)
    pawsh.log("info", "bell:" .. pawsh.i18n_t("ext_i18n.banner"))
end)
"#,
        )
        .unwrap();

        let ext_host = ExternalPluginHost::for_config_dir(&root);
        assert_eq!(ext_host.active_plugin_count(), 0);
        assert!(ext_host.active_hook_flags().is_empty());

        let mut core_host = PluginHost::new();
        let bridge_id = core_host.register(ext_host.as_pawsh_plugin()).unwrap();
        core_host
            .activate_plugin(&bridge_id, &PluginsConfig::default(), &root)
            .unwrap();

        assert_eq!(ext_host.active_plugin_count(), 1);
        assert_eq!(
            ext_host.active_hook_flags(),
            pawsh_plugin_api::HookFlags::ON_BELL
        );
        assert_eq!(core_host.i18n().t("ext_i18n.banner"), "V1 Banner");
        core_host.i18n().set_locale(pawsh_core::Locale::ZhCn);
        assert_eq!(core_host.i18n().t("ext_i18n.banner"), "V1 横幅");

        assert!(ext_host.unload_plugin(&PluginId::from("com.example.i18n_ext")));
        assert_eq!(ext_host.active_plugin_count(), 0);
        assert_eq!(core_host.i18n().t("ext_i18n.banner"), "ext_i18n.banner");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn example_lua_quick_notes_plugin_loads_runs_and_updates_declarative_drawer() {
        let example_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/plugins/lua-quick-notes");
        assert!(
            example_dir.join("plugin.toml").is_file(),
            "missing example plugin at {}",
            example_dir.display()
        );

        let root = make_temp_dir("example-lua-notes");
        let host = ExternalPluginHost::for_config_dir(&root);
        let pid = host.load_plugin_dir(&example_dir).unwrap();
        assert_eq!(pid.as_str(), "com.pawsh.example.lua_quick_notes");
        assert_eq!(host.state_of(&pid), Some(PluginState::Active));

        // Declarative UI drawer, 4 Command Palette commands, and status bar segment populated
        assert_eq!(host.declarative_panels().len(), 1);
        assert_eq!(host.declarative_panels()[0].id, "quick_notes_drawer");
        assert_eq!(host.command_specs().len(), 4);
        assert_eq!(host.status_segments()[0].text, "Notes: 0");

        // Add note via Command Palette -> updates status bar, drawer list, and emits toast
        let add_res = host
            .invoke_command(
                &CommandId::from("ext.notes.add"),
                r#"{"text":"Deploy v2.0.0 release"}"#,
            )
            .unwrap()
            .unwrap();
        assert!(add_res.contains("\"count\":1"));
        assert_eq!(host.status_segments()[0].text, "Notes: 1");
        assert_eq!(host.toasts().len(), 1);

        // CWD change updates drawer subtitle cleanly
        let _ = host.dispatch_host_event(&HostEvent::CwdChanged {
            session_id: SessionId::new(),
            cwd: "/srv/pawsh".to_string(),
        });
        assert_eq!(
            host.declarative_panels()[0].subtitle.as_deref(),
            Some("Context: /srv/pawsh")
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn uninstalled_and_unapproved_plugins_unregister_commands_and_get_zero_caps() {
        let root = make_temp_dir("cmd-sync-and-unapproved");
        let ext_dir = external_plugins_dir(&root);
        let pdir = ext_dir.join("cmd_leak_check");
        std::fs::create_dir_all(&pdir).unwrap();
        std::fs::write(
            pdir.join("plugin.toml"),
            r#"
id = "com.test.cmd_leak"
name = "Cmd Leak Check"
version = "1.0.0"
api_version = 2
entry = "init.lua"
capabilities = ["COMMAND_PALETTE", "STATUS_BAR"]
"#,
        )
        .unwrap();
        std::fs::write(
            pdir.join("init.lua"),
            r#"
pawsh.register_command({ id = "ext.leak.ping", title = "Leak Ping" })
"#,
        )
        .unwrap();

        let host = ExternalPluginHost::for_config_dir(&root);
        let pid = host.load_plugin_dir(&pdir).unwrap();
        let mut reg = pawsh_plugin_api::CommandRegistry::new();
        host.sync_into_command_registry(&mut reg);
        assert!(reg.get(&CommandId::from("ext.leak.ping")).is_some());

        // 1. Unloading plugin + syncing MUST remove orphaned commands from CommandRegistry!
        assert!(host.unload_plugin(&pid));
        host.sync_into_command_registry(&mut reg);
        assert!(
            reg.get(&CommandId::from("ext.leak.ping")).is_none(),
            "unloaded plugin command leaked in CommandRegistry"
        );

        // 2. Reload + sync, then `unregister_all_from_command_registry` clears all external cmds
        let _ = host.load_plugin_dir(&pdir).unwrap();
        host.sync_into_command_registry(&mut reg);
        assert!(reg.get(&CommandId::from("ext.leak.ping")).is_some());
        host.unregister_all_from_command_registry(&mut reg);
        assert!(reg.get(&CommandId::from("ext.leak.ping")).is_none());

        // 3. Persisted grant with `approved: false` MUST grant zero capabilities on load!
        let unapproved_grant = PluginPermissionGrant {
            plugin_id: pid.to_string(),
            approved: false,
            granted_capabilities: ExternalCapabilities::COMMAND_PALETTE
                | ExternalCapabilities::STATUS_BAR,
            approved_domains: vec!["api.example.com".to_string()],
            approved_paths: vec![root.clone()],
            signature_status: SignatureStatus::Unsigned,
        };
        let perm_path = PluginPermissionStore::path_for_config_dir(&root);
        let mut store = PluginPermissionStore::load_from_path(&perm_path);
        store.upsert(unapproved_grant);
        store.save_to_path(&perm_path).unwrap();

        let host2 = ExternalPluginHost::for_config_dir(&root);
        // Because the script calls `register_command` while unapproved gets ZERO capabilities,
        // `load_plugin_dir` faults with CapabilityDenied rather than silently granting caps!
        let err = host2.load_plugin_dir(&pdir).unwrap_err();
        assert!(
            matches!(err, RuntimeError::CapabilityDenied { .. }),
            "expected CapabilityDenied when grant.approved == false, got {err:?}"
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
