#![no_main]

use libfuzzer_sys::fuzz_target;
use pawsh_core::PluginId;
use pawsh_plugin_api::PluginCapabilities;
use pawsh_plugin_runtime::{
    ExternalPluginManifest, LuaVm, PluginHostBridge, SandboxLimits, WasmInstance, WasmModule,
};

const MAX_FUZZ_INPUT: usize = 64 * 1024;

fuzz_target!(|data: &[u8]| {
    if data.len() > MAX_FUZZ_INPUT {
        return;
    }

    let limits = SandboxLimits {
        max_fuel: 8_000,
        max_memory_pages: 2,
        max_call_depth: 16,
        max_stack_depth: 256,
        max_table_entries: 128,
        max_string_bytes: 8_192,
        table_elements: 128,
    };

    // 1. Fuzz TOML manifest parsing and validation.
    if let Ok(text) = std::str::from_utf8(data) {
        if let Ok(manifest) = ExternalPluginManifest::parse_toml(text) {
            let _ = manifest.validate();
        }

        // 2. Fuzz pure-Rust Lua lexer, AST parser, and fuel-metered evaluator.
        let mut vm = LuaVm::new(PluginId::from("fuzz.lua"), limits);
        let mut bridge =
            PluginHostBridge::new(PluginId::from("fuzz.lua"), PluginCapabilities::COMMANDS);
        let _ = vm.eval_chunk(text, &mut bridge);
    }

    // 3. Fuzz pure-Rust WASM binary decoder and fuel-metered stack-machine VM.
    if let Ok(module) = WasmModule::decode(data) {
        let mut bridge =
            PluginHostBridge::new(PluginId::from("fuzz.wasm"), PluginCapabilities::COMMANDS);
        if let Ok(mut inst) =
            WasmInstance::instantiate(PluginId::from("fuzz.wasm"), module, limits, &mut bridge)
            && inst.has_export("activate")
        {
            let _ = inst.call_export("activate", &[], &mut bridge);
        }
    }
});
