//! Property-based parser & VM sandbox tests (`proptest`) and stable-Rust replay smoke tests
//! for `fuzz/corpus/plugin_loaders`.

use std::path::{Path, PathBuf};

use pawsh_core::PluginId;
use pawsh_plugin_api::PluginCapabilities;
use pawsh_plugin_runtime::{
    ExternalPluginManifest, ExternalRuntimeKind, LuaVm, PluginHostBridge, SandboxLimits, ValType,
    WasmBinaryBuilder, WasmInstance, WasmModule, WasmVal, encode_i32,
};
use proptest::prelude::*;

fn strict_fuzz_limits() -> SandboxLimits {
    SandboxLimits {
        max_fuel: 8_000,
        max_memory_pages: 2,
        max_call_depth: 16,
        max_stack_depth: 256,
        max_table_entries: 128,
        max_string_bytes: 8_192,
        table_elements: 128,
    }
}

fn corpus_files(target: &str) -> Vec<(PathBuf, Vec<u8>)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fuzz/corpus")
        .join(target);
    let entries = std::fs::read_dir(&dir).expect("fuzz corpus dir must exist");
    let mut files = Vec::new();
    for entry in entries {
        let path = entry.expect("dir entry").path();
        if path.is_file() {
            let bytes = std::fs::read(&path).expect("fuzz corpus seed must be readable");
            files.push((path, bytes));
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    assert_ne!(
        files.len(),
        0,
        "fuzz corpus for '{target}' must contain deterministic seed files"
    );
    files
}

fn replay_plugin_loader_seed(data: &[u8]) {
    let limits = strict_fuzz_limits();
    if let Ok(text) = std::str::from_utf8(data) {
        if let Ok(manifest) = ExternalPluginManifest::parse_toml(text) {
            let _ = manifest.validate();
        }
        let mut vm = LuaVm::new(PluginId::from("fuzz.lua"), limits);
        let mut bridge =
            PluginHostBridge::new(PluginId::from("fuzz.lua"), PluginCapabilities::COMMANDS);
        let _ = vm.eval_chunk(text, &mut bridge);
    }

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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzz_corpus_smoke_plugin_loaders() {
        for (_path, bytes) in corpus_files("plugin_loaders") {
            replay_plugin_loader_seed(&bytes);
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            cases: 64,
            failure_persistence: None,
            ..ProptestConfig::default()
        })]

        #[test]
        fn prop_manifest_parser_never_panics_and_rejects_traversal(
            raw in "\\PC{0,1024}",
            traversal_prefix in prop_oneof![Just("../"), Just("..\\"), Just("/etc/"), Just("a/../../")],
            ext in prop_oneof![Just("lua"), Just("wasm")],
        ) {
            if let Ok(manifest) = ExternalPluginManifest::parse_toml(&raw) {
                let _ = manifest.validate();
            }

            let bad_toml = format!(
                "id = \"com.example.bad\"\nname = \"Bad\"\nversion = \"1.0.0\"\nentry = '{traversal_prefix}entry.{ext}'\n"
            );
            if let Ok(parsed) = ExternalPluginManifest::parse_toml(&bad_toml) {
                prop_assert!(parsed.validate().is_err());
            }
        }

        #[test]
        fn prop_manifest_valid_entries_infer_runtime_cleanly(
            id_tail in "[a-z][a-z0-9_]{1,14}",
            major in 0u16..20,
            minor in 0u16..50,
            patch in 0u16..50,
            use_wasm in any::<bool>(),
        ) {
            let entry = if use_wasm { "plugin.wasm" } else { "init.lua" };
            let expected_rt = if use_wasm {
                ExternalRuntimeKind::Wasm
            } else {
                ExternalRuntimeKind::Lua
            };
            let toml_str = format!(
                "id = \"com.example.{id_tail}\"\nname = \"Test {id_tail}\"\nversion = \"{major}.{minor}.{patch}\"\nentry = \"{entry}\"\ncapabilities = [\"COMMANDS\"]\n"
            );
            let parsed = ExternalPluginManifest::parse_toml(&toml_str).expect("valid manifest TOML");
            let validated = parsed.validate().expect("valid manifest must validate");
            prop_assert_eq!(validated.runtime, expected_rt);
            prop_assert!(validated.limits.max_fuel >= 1_000);
        }

        #[test]
        fn prop_wasm_decoder_and_vm_never_panic_on_arbitrary_bytes(
            bytes in proptest::collection::vec(any::<u8>(), 0..1024),
        ) {
            let limits = strict_fuzz_limits();
            if let Ok(module) = WasmModule::decode(&bytes) {
                let mut bridge =
                    PluginHostBridge::new(PluginId::from("prop.wasm"), PluginCapabilities::COMMANDS);
                if let Ok(mut inst) = WasmInstance::instantiate(
                    PluginId::from("prop.wasm"),
                    module,
                    limits,
                    &mut bridge,
                ) && inst.has_export("activate")
                {
                    let _ = inst.call_export("activate", &[], &mut bridge);
                }
            }
        }

        #[test]
        fn prop_wasm_builder_i32_constant_roundtrip(val in any::<i32>()) {
            let mut b = WasmBinaryBuilder::new();
            let ty = b.add_type(vec![], vec![ValType::I32]);
            let mut body = Vec::new();
            body.push(0x41); // i32.const
            encode_i32(val, &mut body);
            let f = b.add_function(ty, vec![], body);
            b.export_func("ret_val", f);
            let bytes = b.finish();

            let module = WasmModule::decode(&bytes).expect("generated WASM must decode");
            let mut bridge =
                PluginHostBridge::new(PluginId::from("prop.wasm.const"), PluginCapabilities::empty());
            let mut inst = WasmInstance::instantiate(
                PluginId::from("prop.wasm.const"),
                module,
                strict_fuzz_limits(),
                &mut bridge,
            )
            .expect("instantiate");
            let out = inst
                .call_export("ret_val", &[], &mut bridge)
                .expect("call ret_val");
            prop_assert_eq!(out, vec![WasmVal::I32(val)]);
        }

        #[test]
        fn prop_lua_vm_never_panics_and_enforces_fuel_bounds(
            src in "\\PC{0,1024}",
        ) {
            let limits = strict_fuzz_limits();
            let mut vm = LuaVm::new(PluginId::from("prop.lua"), limits);
            let mut bridge =
                PluginHostBridge::new(PluginId::from("prop.lua"), PluginCapabilities::COMMANDS);
            let _ = vm.eval_chunk(&src, &mut bridge);
            prop_assert!(vm.fuel_remaining() <= limits.max_fuel);
        }
    }
}
