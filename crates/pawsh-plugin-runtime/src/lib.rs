//! Pure-Rust Sandboxed External Third-Party Plugin Runtime (Layer 2) for Pawsh.
//!
//! Dynamically loads external plugins from `<config_dir>/plugins/external/<plugin_dir>/`
//! containing a `plugin.toml` manifest alongside either:
//! - a WebAssembly (`.wasm`) binary executed by our pure-Rust fuel-metered stack-machine VM
//!   ([`wasm_vm`]), OR
//! - a Lua (`.lua`) script executed by our pure-Rust fuel-metered AST interpreter ([`lua_vm`]).
//!
//! Zero C / external VM dependencies: enforces `PluginCapabilities` on every host API call,
//! isolates traps/fuel-exhaustion/panics per plugin, watches `<config_dir>/plugins/external/`
//! for live hot-reload using pure-std mtime + SHA-256 hashing, and bridges cleanly into
//! `pawsh-plugin-api` (`PluginHost`, `CommandRegistry`, `QuickConnectProvider`, `RowHighlighter`).

pub mod api;
pub mod host;
pub mod loader;
pub mod lua_vm;
pub mod manifest;
pub mod wasm_vm;

pub use api::{
    ExternalCommandRegistration, ExternalHighlightRule, ExternalKeybindingRegistration,
    ExternalLogEntry, ExternalPluginContributions, ExternalQuickConnectItem, ExternalSessionHook,
    ExternalSettingDef, ExternalSettingKind, ExternalStatusAlign, ExternalStatusSegment,
    ExternalToast, ExternalTone, PluginHostBridge, RuntimeError,
};
pub use host::{
    ExternalLoadOutcome, ExternalPluginBridgePlugin, ExternalPluginDescriptor, ExternalPluginHost,
    ExternalQuickConnectProvider, ExternalRowHighlighter,
};
pub use loader::{
    EXTERNAL_PLUGINS_REL_DIR, ExternalPluginWatchState, ExternalPluginWatcherHandle,
    ExternalReloadEvent, ExternalWatchOptions, PLUGIN_MANIFEST_FILENAME, PluginDirFingerprint,
    discover_external_plugin_dirs, external_plugins_dir, fingerprint_plugin_dir,
};
pub use lua_vm::{LuaKey, LuaTable, LuaValue, LuaVm};
pub use manifest::{
    DEFAULT_MAX_CALL_DEPTH, DEFAULT_MAX_FUEL, DEFAULT_MAX_MEMORY_PAGES, ExternalPluginManifest,
    ExternalRuntimeKind, SandboxLimits, ValidatedExternalManifest, parse_capability_name,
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
        // log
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

        // handle_echo(): reads event JSON into offset 1024, writes it back as result JSON!
        let mut echo = Vec::new();
        // local 0 = n_bytes
        echo.push(0x41);
        encode_i32(1024, &mut echo);
        echo.push(0x41);
        encode_i32(512, &mut echo);
        echo.push(0x10);
        encode_u32(imp_read_ev, &mut echo);
        echo.push(0x21);
        encode_u32(0, &mut echo);
        // write_result_json(1024, local 0)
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

    #[test]
    fn end_to_end_wasm_and_lua_plugins_load_execute_highlight_and_bridge_to_plugin_host() {
        let root = make_temp_dir("e2e");
        let ext_root = external_plugins_dir(&root);

        // 1. Write WASM external plugin
        let wasm_dir = ext_root.join("demo-wasm");
        std::fs::create_dir_all(&wasm_dir).unwrap();
        std::fs::write(
            wasm_dir.join("plugin.toml"),
            r#"
id = "com.example.demo_wasm"
name = "Demo WASM"
version = "0.1.0"
description = "End-to-end WASM plugin"
author = "Pawsh Test"
entry = "plugin.wasm"
capabilities = ["COMMANDS", "KEYBINDINGS", "STATUS_BAR", "ROW_HIGHLIGHTER", "QUICK_CONNECT", "OVERLAY_UI"]
"#,
        )
        .unwrap();
        std::fs::write(wasm_dir.join("plugin.wasm"), build_demo_wasm_bytes()).unwrap();

        // 2. Write Lua external plugin
        let lua_dir = ext_root.join("demo-lua");
        std::fs::create_dir_all(&lua_dir).unwrap();
        std::fs::write(
            lua_dir.join("plugin.toml"),
            r#"
id = "com.example.demo_lua"
name = "Demo Lua"
version = "0.2.0"
description = "End-to-end Lua plugin"
author = "Pawsh Test"
entry = "init.lua"
capabilities = ["COMMANDS", "KEYBINDINGS", "STATUS_BAR", "ROW_HIGHLIGHTER", "QUICK_CONNECT", "SESSION_HOOKS", "SETTINGS_UI"]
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
        assert_eq!(ext_host.toasts().len(), 1);
        assert_eq!(ext_host.settings_schemas().len(), 1);

        // Quick-connect bridge returns both WASM & Lua entries
        let qc_entries: Vec<_> = core_host
            .quick_connect_providers()
            .iter()
            .flat_map(|p| p.search_entries(""))
            .collect();
        assert_eq!(qc_entries.len(), 2);

        // RowHighlighter highlights BOTH WASM ("FATAL") and Lua ("WARN") rules!
        let hl = ext_host.row_highlighter();
        assert!(hl.is_enabled());
        let mut spans = Vec::new();
        hl.highlight_row("FATAL and WARN line", None, &mut spans);
        assert_eq!(spans.len(), 2);

        // Invoke WASM command reading event JSON & echoing it back
        let wasm_out = ext_host
            .invoke_command(&CommandId::from("ext.wasm.echo"), r#"{"msg":"hi"}"#)
            .unwrap();
        assert_eq!(wasm_out.as_deref(), Some(r#"{"msg":"hi"}"#));

        // Invoke Lua command closure
        let lua_out = ext_host
            .invoke_command(&CommandId::from("ext.lua.ping"), r#"{"who":"pawsh"}"#)
            .unwrap()
            .unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&lua_out).unwrap();
        assert_eq!(parsed["pong"], serde_json::json!(true));
        assert_eq!(parsed["from"], serde_json::json!("pawsh"));

        // Dispatch HostEvent -> Lua session_opened hook updates status segment!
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
    fn capability_denial_and_fuel_exhaustion_fault_isolate_offending_plugin_only() {
        let root = make_temp_dir("isolation");
        let ext_root = external_plugins_dir(&root);

        // Healthy plugin
        let ok_dir = ext_root.join("good-lua");
        std::fs::create_dir_all(&ok_dir).unwrap();
        std::fs::write(
            ok_dir.join("plugin.toml"),
            r#"
id = "com.example.good"
name = "Good"
version = "1.0.0"
entry = "main.lua"
capabilities = ["COMMANDS"]
"#,
        )
        .unwrap();
        std::fs::write(
            ok_dir.join("main.lua"),
            r#"pawsh.register_command({ id = "good.cmd", title = "Good Cmd" })"#,
        )
        .unwrap();

        // Capability-violating plugin (no STATUS_BAR capability!)
        let denied_dir = ext_root.join("denied-lua");
        std::fs::create_dir_all(&denied_dir).unwrap();
        std::fs::write(
            denied_dir.join("plugin.toml"),
            r#"
id = "com.example.denied"
name = "Denied"
version = "1.0.0"
entry = "main.lua"
capabilities = ["COMMANDS"]
"#,
        )
        .unwrap();
        std::fs::write(
            denied_dir.join("main.lua"),
            r#"pawsh.set_status_segment({ id = "sneaky", text = "nope" })"#,
        )
        .unwrap();

        // Infinite-loop fuel-exhaustion plugin
        let spin_dir = ext_root.join("spin-lua");
        std::fs::create_dir_all(&spin_dir).unwrap();
        std::fs::write(
            spin_dir.join("plugin.toml"),
            r#"
id = "com.example.spin"
name = "Spinner"
version = "1.0.0"
entry = "main.lua"
capabilities = []
max_fuel = 1500
"#,
        )
        .unwrap();
        std::fs::write(spin_dir.join("main.lua"), "while true do end").unwrap();

        let host = ExternalPluginHost::for_config_dir(&root);
        let _ = host.load_all();

        assert_eq!(
            host.state_of(&PluginId::from("com.example.good")),
            Some(PluginState::Active)
        );
        assert_eq!(
            host.state_of(&PluginId::from("com.example.denied")),
            Some(PluginState::Faulted)
        );
        assert!(
            host.fault_reason(&PluginId::from("com.example.denied"))
                .unwrap()
                .contains("STATUS_BAR_UI")
        );
        assert_eq!(
            host.state_of(&PluginId::from("com.example.spin")),
            Some(PluginState::Faulted)
        );
        assert!(
            host.fault_reason(&PluginId::from("com.example.spin"))
                .unwrap()
                .contains("fuel")
        );
        // Healthy plugin's contributions remain intact
        assert_eq!(host.command_specs().len(), 1);
        assert_eq!(host.status_segments().len(), 0);

        let _ = std::fs::remove_dir_all(&root);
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

        // Also test single-plugin PawshPlugin adapter registration & teardown
        let mut single_host = PluginHost::new();
        let adapter = host
            .create_plugin_adapter(&PluginId::from("com.example.live"))
            .unwrap();
        let adapter_id = single_host.register(adapter).unwrap();
        single_host
            .activate_plugin(&adapter_id, &PluginsConfig::default(), &root)
            .unwrap();
        assert!(
            single_host
                .commands()
                .get(&CommandId::from("live.cmd"))
                .is_some()
        );
        single_host.deactivate_plugin(&adapter_id).unwrap();
        assert!(
            single_host
                .commands()
                .get(&CommandId::from("live.cmd"))
                .is_none()
        );

        // Re-create watch state with small debounce and modify init.lua on disk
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
        // First poll starts debounce window
        assert_eq!(watcher.poll_once(t0).len(), 0);
        // After debounce quiet period, Modified event fires!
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
        assert_eq!(host.command_specs()[0].title, "V2 Command");

        // Now delete plugin directory -> hot-reload unloads it cleanly!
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
        assert_eq!(host.command_specs().len(), 0);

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
entry = "init.lua"
capabilities = ["SESSION_HOOKS"]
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
        // Zero active plugins -> fast-path returns empty without locking or serializing.
        assert!(
            ext_host
                .dispatch_host_event(&HostEvent::SessionBell {
                    session_id: SessionId::new(),
                })
                .is_empty()
        );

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
        // Unsubscribed event fast-paths out cleanly.
        assert!(
            ext_host
                .dispatch_host_event(&HostEvent::CwdChanged {
                    session_id: SessionId::new(),
                    cwd: "/tmp".to_string(),
                })
                .is_empty()
        );

        // Dynamic translations are visible on core_host.i18n() in both locales.
        assert_eq!(core_host.i18n().t("ext_i18n.banner"), "V1 Banner");
        core_host.i18n().set_locale(pawsh_core::Locale::ZhCn);
        assert_eq!(core_host.i18n().t("ext_i18n.banner"), "V1 横幅");

        // Reload replaces old dynamic keys cleanly.
        std::fs::write(
            plugin_dir.join("init.lua"),
            r#"
pawsh.i18n_register("en", "ext_i18n", { banner_v2 = "V2 Banner" })
"#,
        )
        .unwrap();
        ext_host.reload_plugin_dir(&plugin_dir).unwrap();
        core_host.i18n().set_locale(pawsh_core::Locale::En);
        assert_eq!(core_host.i18n().t("ext_i18n.banner"), "ext_i18n.banner");
        assert_eq!(core_host.i18n().t("ext_i18n.banner_v2"), "V2 Banner");
        assert!(ext_host.active_hook_flags().is_empty());

        // Unloading purges dynamic translations completely.
        assert!(ext_host.unload_plugin(&PluginId::from("com.example.i18n_ext")));
        assert_eq!(ext_host.active_plugin_count(), 0);
        assert_eq!(
            core_host.i18n().t("ext_i18n.banner_v2"),
            "ext_i18n.banner_v2"
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
