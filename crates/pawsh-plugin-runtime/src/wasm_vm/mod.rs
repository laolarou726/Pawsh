//! Pure-Rust full-spec WebAssembly plugin sandbox powered by `wasmi` 2.0.
//!
//! Zero C/C++/CMake/OpenSSL dependencies: enforces strict instruction fuel metering
//! (`Config::consume_fuel(true)`), linear memory & table growth caps (`StoreLimits` +
//! `Store::limiter`), call-stack/recursion limits, and capability-gated `"pawsh"` host imports.
//! Supports both Pawsh's stable ABI v2 (`pawsh_plugin_abi_version`, `pawsh_alloc`,
//! `pawsh_dealloc`, `pawsh_init`, `pawsh_handle_event`, `pawsh_command`, `pawsh_render_panel`)
//! produced by `rustc --target wasm32-unknown-unknown`, `clang --target=wasm32`, or TinyGo,
//! and backward-compatible `activate` / named-export modules.

pub mod builder;
mod host_imports;

pub use builder::{
    ExportKind, FuncType, ValType, WASM_PAGE_SIZE, WasmBinaryBuilder, WasmVal, encode_i32,
    encode_u32,
};

use crate::api::{PluginHostBridge, RuntimeError};
use crate::manifest::{CURRENT_PLUGIN_API_VERSION, SandboxLimits};
use host_imports::{WasmHostError, register_pawsh_host_imports};
use pawsh_core::PluginId;
use wasmi::{
    CompilationMode, Config, Engine, Error, Extern, Instance, Linker, Memory, Module, Store,
    StoreLimits, StoreLimitsBuilder, TrapCode, Val,
};

/// Cached oversized host response retained across a guest's buffer-resize retry
/// (`-needed_len` -> retry with larger buffer) so side-effectful host calls
/// (`http_request`, `fs_read_file`, `terminal_read_scrollback`) execute strictly once.
pub(super) struct CachedHostResponse {
    pub(super) api: &'static str,
    pub(super) req_json: String,
    pub(super) payload: Vec<u8>,
}

/// Internal per-instance store state owned by [`wasmi::Store`].
pub(super) struct WasmStoreState {
    pub(super) plugin_id: PluginId,
    pub(super) max_string_bytes: usize,
    pub(super) store_limits: StoreLimits,
    /// Temporarily moved into the store for the duration of a guest call and returned
    /// immediately afterward (100% safe Rust, zero raw pointers).
    pub(super) bridge: Option<PluginHostBridge>,
    /// Single-slot response cache for buffer-resize retries inside a single guest invocation.
    pub(super) cached_host_response: Option<CachedHostResponse>,
}

/// Compiled full-spec WebAssembly module ready for sandboxed instantiation in [`WasmInstance`].
#[derive(Clone, Debug)]
pub struct WasmModule {
    engine: Engine,
    module: Module,
    exported_funcs: Vec<String>,
}

impl WasmModule {
    /// Compiles and validates a standard WebAssembly binary (`.wasm`) with `wasmi`,
    /// enabling fuel metering, eager compilation, and full WebAssembly 2.0 proposals
    /// (multi-value, bulk-memory, mutable-global, sign-extension, saturating-float-to-int,
    /// reference-types, tail-call).
    pub fn decode(bytes: &[u8]) -> Result<Self, RuntimeError> {
        Self::decode_with_limits(bytes, SandboxLimits::default())
    }

    /// Compiles and validates `bytes` using recursion/stack bounds derived from `limits`.
    pub fn decode_with_limits(bytes: &[u8], limits: SandboxLimits) -> Result<Self, RuntimeError> {
        let clamped = limits.clamped();
        let mut config = Config::default();
        config.consume_fuel(true);
        config.compilation_mode(CompilationMode::Eager);
        config.set_max_recursion_depth(clamped.max_call_depth);
        // `wasmi` value stack height is measured in bytes (8 bytes per stack slot minimum).
        let stack_bytes = clamped.max_stack_depth.saturating_mul(16).max(64 * 1024);
        config.set_max_stack_height(stack_bytes);

        let engine = Engine::new(&config);
        let module =
            Module::new(&engine, bytes).map_err(|err| RuntimeError::WasmDecode(err.to_string()))?;

        let mut exported_funcs: Vec<String> = module
            .exports()
            .filter_map(|exp| exp.ty().func().is_some().then(|| exp.name().to_string()))
            .collect();
        exported_funcs.sort();

        Ok(Self {
            engine,
            module,
            exported_funcs,
        })
    }

    /// Returns the sorted list of exported function names.
    pub fn exported_functions(&self) -> Vec<String> {
        self.exported_funcs.clone()
    }
}

/// RAII guard that temporarily moves `&mut PluginHostBridge` into `Store<WasmStoreState>`
/// and unconditionally restores it on drop (even on trap or unwind).
struct ScopedBridgeMove<'a> {
    store: &'a mut Store<WasmStoreState>,
    target: &'a mut PluginHostBridge,
}

impl<'a> ScopedBridgeMove<'a> {
    fn enter(store: &'a mut Store<WasmStoreState>, target: &'a mut PluginHostBridge) -> Self {
        let placeholder = PluginHostBridge::new(target.plugin_id().clone(), target.capabilities());
        let owned = std::mem::replace(target, placeholder);
        store.data_mut().bridge = Some(owned);
        store.data_mut().cached_host_response = None;
        Self { store, target }
    }

    fn store_mut(&mut self) -> &mut Store<WasmStoreState> {
        self.store
    }
}

impl Drop for ScopedBridgeMove<'_> {
    fn drop(&mut self) {
        self.store.data_mut().cached_host_response = None;
        if let Some(owned) = self.store.data_mut().bridge.take() {
            *self.target = owned;
        }
    }
}

/// Instantiated, fuel-metered, memory- & table-bounded `wasmi` WebAssembly sandbox instance.
pub struct WasmInstance {
    plugin_id: PluginId,
    limits: SandboxLimits,
    store: Store<WasmStoreState>,
    instance: Instance,
    exported_funcs: Vec<String>,
    last_fuel_remaining: u64,
}

impl WasmInstance {
    /// Instantiates `module` inside strict memory, table, and fuel bounds and verifies
    /// `pawsh_plugin_abi_version()` when exported.
    pub fn instantiate(
        plugin_id: PluginId,
        module: WasmModule,
        limits: SandboxLimits,
        bridge: &mut PluginHostBridge,
    ) -> Result<Self, RuntimeError> {
        let clamped = limits.clamped();
        let max_mem_bytes = (clamped.max_memory_pages as usize).saturating_mul(WASM_PAGE_SIZE);
        let store_limits = StoreLimitsBuilder::new()
            .memory_size(max_mem_bytes)
            .table_elements(clamped.table_elements)
            .instances(2)
            .memories(1)
            .tables(4)
            .trap_on_grow_failure(true)
            .build();

        let state = WasmStoreState {
            plugin_id: plugin_id.clone(),
            max_string_bytes: clamped.max_string_bytes,
            store_limits,
            bridge: None,
            cached_host_response: None,
        };
        let mut store = Store::new(&module.engine, state);
        store.limiter(|s| &mut s.store_limits);
        store
            .set_fuel(clamped.max_fuel)
            .map_err(|err| RuntimeError::WasmTrap(err.to_string()))?;

        let mut linker = Linker::<WasmStoreState>::new(&module.engine);
        register_pawsh_host_imports(&mut linker)?;

        let instance = {
            let mut guard = ScopedBridgeMove::enter(&mut store, bridge);
            linker
                .instantiate_and_start(guard.store_mut(), &module.module)
                .map_err(|err| map_wasmi_error(&plugin_id, clamped.max_fuel, &err))?
        };

        let last_fuel_remaining = store.get_fuel().unwrap_or(0);
        let mut wasm_inst = Self {
            plugin_id: plugin_id.clone(),
            limits: clamped,
            store,
            instance,
            exported_funcs: module.exported_funcs,
            last_fuel_remaining,
        };

        // If the module exports `pawsh_plugin_abi_version`, enforce strict API v2 match.
        if wasm_inst.has_export("pawsh_plugin_abi_version") {
            let ver_vals = wasm_inst.call_export("pawsh_plugin_abi_version", &[], bridge)?;
            let abi_ver = ver_vals
                .first()
                .copied()
                .ok_or_else(|| {
                    RuntimeError::WasmTrap("pawsh_plugin_abi_version returned no value".to_string())
                })?
                .as_i32()?;
            let found = u32::try_from(abi_ver).unwrap_or(0);
            if found != CURRENT_PLUGIN_API_VERSION {
                return Err(RuntimeError::IncompatibleApiVersion {
                    plugin_id,
                    found,
                    supported: CURRENT_PLUGIN_API_VERSION,
                });
            }
        }

        Ok(wasm_inst)
    }

    /// Returns `true` if the module exports a function named `name`.
    pub fn has_export(&self, name: &str) -> bool {
        self.exported_funcs.iter().any(|n| n == name)
    }

    /// Returns remaining fuel from the most recent invocation.
    pub const fn fuel_remaining(&self) -> u64 {
        self.last_fuel_remaining
    }

    /// Returns a read-only view of the sandbox linear memory (empty if module defines no memory).
    pub fn memory(&self) -> &[u8] {
        match self.instance.get_export(&self.store, "memory") {
            Some(Extern::Memory(mem)) => mem.data(&self.store),
            _ => &[],
        }
    }

    /// Calls `pawsh_init` if exported, otherwise falls back to legacy `activate`.
    pub fn activate(&mut self, bridge: &mut PluginHostBridge) -> Result<(), RuntimeError> {
        if self.has_export("pawsh_init") {
            let vals = self.call_export("pawsh_init", &[], bridge)?;
            if let Some(code) = vals.first().and_then(|v| v.as_i32().ok())
                && code != 0
            {
                return Err(RuntimeError::WasmTrap(format!(
                    "pawsh_init returned non-zero status code {code}"
                )));
            }
        } else if self.has_export("activate") {
            let _ = self.call_export("activate", &[], bridge)?;
        }
        Ok(())
    }

    /// Dispatches a Command Palette / declarative UI command using either ABI v2
    /// `pawsh_command(cmd_ptr, cmd_len, args_ptr, args_len)` or a legacy named export.
    pub fn invoke_command(
        &mut self,
        command_id: &str,
        handler_name: Option<&str>,
        args_json: &str,
        bridge: &mut PluginHostBridge,
    ) -> Result<Option<String>, RuntimeError> {
        if let Some(export) = handler_name
            && self.has_export(export)
        {
            let _ = self.call_export(export, &[], bridge)?;
            return Ok(bridge.take_result_json());
        }
        if self.has_export("pawsh_command") && self.has_export("pawsh_alloc") {
            let (cmd_ptr, cmd_len) = self.alloc_and_write(command_id.as_bytes(), bridge)?;
            let (args_ptr, args_len) = self.alloc_and_write(args_json.as_bytes(), bridge)?;
            let call_res = self.call_export(
                "pawsh_command",
                &[
                    WasmVal::I32(cmd_ptr),
                    WasmVal::I32(cmd_len),
                    WasmVal::I32(args_ptr),
                    WasmVal::I32(args_len),
                ],
                bridge,
            );
            self.best_effort_dealloc(cmd_ptr, cmd_len, bridge);
            self.best_effort_dealloc(args_ptr, args_len, bridge);
            let vals = call_res?;
            if let Some(code) = vals.first().and_then(|v| v.as_i32().ok())
                && code != 0
            {
                return Err(RuntimeError::WasmTrap(format!(
                    "pawsh_command('{command_id}') returned error code {code}"
                )));
            }
            return Ok(bridge.take_result_json());
        }
        if self.has_export("on_command") {
            let _ = self.call_export("on_command", &[], bridge)?;
            return Ok(bridge.take_result_json());
        }
        Ok(None)
    }

    /// Dispatches a subscribed session event using ABI v2 `pawsh_handle_event(ptr, len)` or
    /// legacy named handler exports.
    pub fn dispatch_event(
        &mut self,
        handlers: &[String],
        event_json: &str,
        bridge: &mut PluginHostBridge,
    ) -> Result<(), RuntimeError> {
        let mut invoked_named = false;
        for handler in handlers {
            if handler != "pawsh_handle_event" && self.has_export(handler) {
                let _ = self.call_export(handler, &[], bridge)?;
                invoked_named = true;
            }
        }
        if !invoked_named && self.has_export("pawsh_handle_event") && self.has_export("pawsh_alloc")
        {
            let (ptr, len) = self.alloc_and_write(event_json.as_bytes(), bridge)?;
            let call_res = self.call_export(
                "pawsh_handle_event",
                &[WasmVal::I32(ptr), WasmVal::I32(len)],
                bridge,
            );
            self.best_effort_dealloc(ptr, len, bridge);
            let vals = call_res?;
            if let Some(code) = vals.first().and_then(|v| v.as_i32().ok())
                && code != 0
            {
                return Err(RuntimeError::WasmTrap(format!(
                    "pawsh_handle_event returned error code {code}"
                )));
            }
        }
        Ok(())
    }

    /// Invokes ABI v2 `pawsh_render_panel(panel_ptr, panel_len)` if exported.
    pub fn render_panel(
        &mut self,
        panel_id: &str,
        bridge: &mut PluginHostBridge,
    ) -> Result<(), RuntimeError> {
        if !self.has_export("pawsh_render_panel") || !self.has_export("pawsh_alloc") {
            return Ok(());
        }
        let (ptr, len) = self.alloc_and_write(panel_id.as_bytes(), bridge)?;
        let call_res = self.call_export(
            "pawsh_render_panel",
            &[WasmVal::I32(ptr), WasmVal::I32(len)],
            bridge,
        );
        self.best_effort_dealloc(ptr, len, bridge);
        let vals = call_res?;
        if let Some(code) = vals.first().and_then(|v| v.as_i32().ok())
            && code != 0
        {
            return Err(RuntimeError::WasmTrap(format!(
                "pawsh_render_panel('{panel_id}') returned error code {code}"
            )));
        }
        Ok(())
    }

    /// Invokes any exported WASM function with a fresh per-call fuel budget.
    pub fn call_export(
        &mut self,
        name: &str,
        args: &[WasmVal],
        bridge: &mut PluginHostBridge,
    ) -> Result<Vec<WasmVal>, RuntimeError> {
        let Some(Extern::Func(func)) = self.instance.get_export(&self.store, name) else {
            return Err(RuntimeError::WasmTrap(format!(
                "exported WASM function '{name}' not found"
            )));
        };

        self.store
            .set_fuel(self.limits.max_fuel)
            .map_err(|err| RuntimeError::WasmTrap(err.to_string()))?;

        let func_ty = func.ty(&self.store);
        let wasmi_args: Vec<Val> = args.iter().copied().map(WasmVal::to_wasmi).collect();
        let mut raw_results: Vec<Val> = func_ty
            .results()
            .iter()
            .map(|ty| Val::default_for_ty(*ty))
            .collect();

        let call_outcome = {
            let mut guard = ScopedBridgeMove::enter(&mut self.store, bridge);
            func.call(guard.store_mut(), &wasmi_args, &mut raw_results)
        };

        self.last_fuel_remaining = self.store.get_fuel().unwrap_or(0);
        call_outcome.map_err(|err| map_wasmi_error(&self.plugin_id, self.limits.max_fuel, &err))?;

        raw_results.iter().map(WasmVal::from_wasmi).collect()
    }

    fn alloc_and_write(
        &mut self,
        bytes: &[u8],
        bridge: &mut PluginHostBridge,
    ) -> Result<(i32, i32), RuntimeError> {
        let len_i32 = i32::try_from(bytes.len()).map_err(|_| {
            RuntimeError::WasmTrap("guest allocation payload exceeds i32::MAX".to_string())
        })?;
        if bytes.is_empty() {
            return Ok((0, 0));
        }
        let vals = self.call_export("pawsh_alloc", &[WasmVal::I32(len_i32)], bridge)?;
        let ptr = vals
            .first()
            .copied()
            .ok_or_else(|| RuntimeError::WasmTrap("pawsh_alloc returned no pointer".to_string()))?
            .as_i32()?;
        let start = usize::try_from(ptr).map_err(|_| RuntimeError::MemoryOutOfBounds {
            plugin_id: self.plugin_id.clone(),
            offset: 0,
            len: bytes.len(),
            memory_size: self.memory().len(),
        })?;
        let Some(Extern::Memory(mem)) = self.instance.get_export(&self.store, "memory") else {
            return Err(RuntimeError::WasmTrap(
                "guest module missing exported 'memory'".to_string(),
            ));
        };
        write_into_memory(&self.plugin_id, &mut self.store, mem, start, bytes)?;
        Ok((ptr, len_i32))
    }

    fn best_effort_dealloc(&mut self, ptr: i32, len: i32, bridge: &mut PluginHostBridge) {
        if ptr > 0 && len > 0 && self.has_export("pawsh_dealloc") {
            let _ = self.call_export(
                "pawsh_dealloc",
                &[WasmVal::I32(ptr), WasmVal::I32(len)],
                bridge,
            );
        }
    }
}

fn write_into_memory(
    plugin_id: &PluginId,
    store: &mut Store<WasmStoreState>,
    mem: Memory,
    start: usize,
    bytes: &[u8],
) -> Result<(), RuntimeError> {
    let data = mem.data_mut(store);
    let end = start
        .checked_add(bytes.len())
        .ok_or_else(|| RuntimeError::MemoryOutOfBounds {
            plugin_id: plugin_id.clone(),
            offset: start,
            len: bytes.len(),
            memory_size: data.len(),
        })?;
    if end > data.len() {
        return Err(RuntimeError::MemoryOutOfBounds {
            plugin_id: plugin_id.clone(),
            offset: start,
            len: bytes.len(),
            memory_size: data.len(),
        });
    }
    data[start..end].copy_from_slice(bytes);
    Ok(())
}

fn map_wasmi_error(plugin_id: &PluginId, fuel_limit: u64, err: &Error) -> RuntimeError {
    if let Some(host) = err.downcast_ref::<WasmHostError>() {
        return match &host.0 {
            RuntimeError::CapabilityDenied {
                plugin_id,
                capability,
                api,
            } => RuntimeError::CapabilityDenied {
                plugin_id: plugin_id.clone(),
                capability,
                api,
            },
            RuntimeError::NetworkDenied {
                plugin_id,
                url,
                reason,
            } => RuntimeError::NetworkDenied {
                plugin_id: plugin_id.clone(),
                url: url.clone(),
                reason: reason.clone(),
            },
            RuntimeError::FilesystemDenied {
                plugin_id,
                path,
                reason,
            } => RuntimeError::FilesystemDenied {
                plugin_id: plugin_id.clone(),
                path: path.clone(),
                reason: reason.clone(),
            },
            RuntimeError::TerminalDenied { plugin_id, reason } => RuntimeError::TerminalDenied {
                plugin_id: plugin_id.clone(),
                reason: reason.clone(),
            },
            RuntimeError::MemoryOutOfBounds {
                plugin_id,
                offset,
                len,
                memory_size,
            } => RuntimeError::MemoryOutOfBounds {
                plugin_id: plugin_id.clone(),
                offset: *offset,
                len: *len,
                memory_size: *memory_size,
            },
            RuntimeError::InvalidArgument(msg) => RuntimeError::InvalidArgument(msg.clone()),
            other => RuntimeError::WasmTrap(other.to_string()),
        };
    }

    if let Some(trap) = err.as_trap_code() {
        return match trap {
            TrapCode::OutOfFuel => RuntimeError::FuelExhausted {
                plugin_id: plugin_id.clone(),
                limit: fuel_limit,
            },
            TrapCode::StackOverflow => RuntimeError::CallDepthExceeded {
                plugin_id: plugin_id.clone(),
                limit: 0,
            },
            other => RuntimeError::WasmTrap(format!("{other:?}")),
        };
    }

    RuntimeError::WasmTrap(err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::ExternalCapabilities;
    use pawsh_core::{I18nRegistry, Locale};
    use std::sync::Arc;

    #[test]
    fn wasmi_executes_multi_value_and_bulk_memory_standard_wasm() {
        let wat = r#"
            (module
                (memory (export "memory") 1 4)
                (data (i32.const 16) "Pawsh-Wasmi")
                (func (export "swap_and_sum") (param i32 i32) (result i32 i32)
                    local.get 1
                    local.get 0
                    local.get 0
                    local.get 1
                    i32.add
                    drop
                )
                (func (export "copy_bulk") (result i32)
                    ;; bulk-memory memory.copy from offset 16 -> offset 64 (11 bytes)
                    i32.const 64
                    i32.const 16
                    i32.const 11
                    memory.copy
                    i32.const 11
                )
            )
        "#;
        let module = WasmModule::decode(wat.as_bytes()).expect("decode wat");
        let mut bridge = PluginHostBridge::new(
            PluginId::from("com.test.wasmi_spec"),
            pawsh_plugin_api::PluginCapabilities::empty(),
        );
        let mut inst = WasmInstance::instantiate(
            PluginId::from("com.test.wasmi_spec"),
            module,
            SandboxLimits::default(),
            &mut bridge,
        )
        .expect("instantiate");

        let res = inst
            .call_export(
                "swap_and_sum",
                &[WasmVal::I32(10), WasmVal::I32(25)],
                &mut bridge,
            )
            .expect("multi-value call");
        assert_eq!(res, vec![WasmVal::I32(25), WasmVal::I32(10)]);

        let copied = inst
            .call_export("copy_bulk", &[], &mut bridge)
            .expect("bulk memory copy");
        assert_eq!(copied, vec![WasmVal::I32(11)]);
        assert_eq!(&inst.memory()[64..75], b"Pawsh-Wasmi");
    }

    #[test]
    fn wasmi_enforces_fuel_exhaustion_and_memory_table_store_limits() {
        // 1. Fuel exhaustion on infinite loop
        let loop_wat = r#"
            (module
                (func (export "spin")
                    (loop $l
                        br $l
                    )
                )
            )
        "#;
        let limits = SandboxLimits {
            max_fuel: 2_000,
            max_memory_pages: 2,
            ..SandboxLimits::default()
        };
        let module = WasmModule::decode_with_limits(loop_wat.as_bytes(), limits).unwrap();
        let mut bridge = PluginHostBridge::new(
            PluginId::from("com.test.spin"),
            pawsh_plugin_api::PluginCapabilities::empty(),
        );
        let mut inst =
            WasmInstance::instantiate(PluginId::from("com.test.spin"), module, limits, &mut bridge)
                .unwrap();
        let err = inst.call_export("spin", &[], &mut bridge).unwrap_err();
        assert!(matches!(err, RuntimeError::FuelExhausted { .. }));

        // 2. Linear memory growth beyond cap traps via StoreLimits
        let grow_wat = r#"
            (module
                (memory (export "memory") 1)
                (func (export "oom") (result i32)
                    i32.const 10
                    memory.grow
                )
            )
        "#;
        let grow_mod = WasmModule::decode_with_limits(grow_wat.as_bytes(), limits).unwrap();
        let mut inst2 = WasmInstance::instantiate(
            PluginId::from("com.test.oom"),
            grow_mod,
            limits,
            &mut bridge,
        )
        .unwrap();
        let oom_err = inst2.call_export("oom", &[], &mut bridge).unwrap_err();
        assert!(matches!(oom_err, RuntimeError::WasmTrap(_)));

        // 3. Oversized initial memory declaration rejected on instantiation
        let huge_init_wat = r#"(module (memory (export "memory") 10))"#;
        let huge_mod = WasmModule::decode_with_limits(huge_init_wat.as_bytes(), limits).unwrap();
        let init_err = WasmInstance::instantiate(
            PluginId::from("com.test.huge"),
            huge_mod,
            limits,
            &mut bridge,
        );
        assert!(init_err.is_err());
    }

    #[test]
    fn wasmi_enforces_abi_v2_version_and_runs_abi_v2_exports_with_capability_checks() {
        // Incompatible ABI v1 rejected at instantiate time
        let bad_abi_wat = r#"
            (module
                (memory (export "memory") 1)
                (func (export "pawsh_plugin_abi_version") (result i32)
                    i32.const 1
                )
            )
        "#;
        let bad_mod = WasmModule::decode(bad_abi_wat.as_bytes()).unwrap();
        let mut bridge = PluginHostBridge::new(
            PluginId::from("com.test.old_abi"),
            pawsh_plugin_api::PluginCapabilities::empty(),
        );
        let err = WasmInstance::instantiate(
            PluginId::from("com.test.old_abi"),
            bad_mod,
            SandboxLimits::default(),
            &mut bridge,
        );
        assert!(matches!(
            err,
            Err(RuntimeError::IncompatibleApiVersion { found: 1, .. })
        ));

        // Valid ABI v2 guest allocating memory, registering command, setting panel, and echoing args
        let abi_v2_wat = r#"
            (module
                (import "pawsh" "register_command" (func $reg_cmd (param i32 i32) (result i32)))
                (import "pawsh" "set_declarative_panel" (func $set_panel (param i32 i32) (result i32)))
                (import "pawsh" "write_result_json" (func $write_res (param i32 i32) (result i32)))
                (memory (export "memory") 1 4)
                (global $bump (mut i32) (i32.const 4096))
                (data (i32.const 64) "{\"id\":\"ext.abi2.run\",\"title\":\"ABI2 Run\"}")
                (data (i32.const 256) "{\"id\":\"p1\",\"title\":\"ABI2 Panel\",\"nodes\":[{\"kind\":\"badge\",\"label\":\"OK\",\"tone\":\"success\"}]}")
                (func (export "pawsh_plugin_abi_version") (result i32)
                    i32.const 2
                )
                (func (export "pawsh_alloc") (param $size i32) (result i32)
                    (local $ptr i32)
                    global.get $bump
                    local.set $ptr
                    global.get $bump
                    local.get $size
                    i32.add
                    global.set $bump
                    local.get $ptr
                )
                (func (export "pawsh_dealloc") (param i32 i32))
                (func (export "pawsh_init") (result i32)
                    i32.const 64
                    i32.const 40
                    call $reg_cmd
                    drop
                    i32.const 256
                    i32.const 89
                    call $set_panel
                    drop
                    i32.const 0
                )
                (func (export "pawsh_command") (param $cp i32) (param $cl i32) (param $ap i32) (param $al i32) (result i32)
                    local.get $ap
                    local.get $al
                    call $write_res
                    drop
                    i32.const 0
                )
            )
        "#;
        let ok_mod = WasmModule::decode(abi_v2_wat.as_bytes()).unwrap();
        let i18n = Arc::new(I18nRegistry::with_core_bundles(Locale::En));
        let scope = i18n.alloc_scope();
        let mut ok_bridge = PluginHostBridge::with_external_capabilities(
            PluginId::from("com.test.abi2"),
            ExternalCapabilities::COMMAND_PALETTE | ExternalCapabilities::DECLARATIVE_UI,
            Vec::new(),
            Vec::new(),
            i18n,
            scope,
        );
        let mut inst = WasmInstance::instantiate(
            PluginId::from("com.test.abi2"),
            ok_mod,
            SandboxLimits::default(),
            &mut ok_bridge,
        )
        .unwrap();
        inst.activate(&mut ok_bridge).unwrap();
        assert_eq!(ok_bridge.contributions().commands.len(), 1);
        assert_eq!(ok_bridge.contributions().declarative_panels.len(), 1);

        let cmd_out = inst
            .invoke_command("ext.abi2.run", None, r#"{"hello":"wasmi"}"#, &mut ok_bridge)
            .unwrap();
        assert_eq!(cmd_out.as_deref(), Some(r#"{"hello":"wasmi"}"#));
    }

    #[test]
    fn wasmi_buffer_resize_retry_executes_http_request_strictly_once() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let hit_count = Arc::new(AtomicUsize::new(0));
        let hits_bg = Arc::clone(&hit_count);

        // Return a 5 KiB body (> initial guest buffer) and count HTTP hits.
        let large_body = "X".repeat(5_120);
        let server = std::thread::spawn(move || {
            listener
                .set_nonblocking(false)
                .expect("blocking test listener");
            if let Ok((mut stream, _)) = listener.accept() {
                hits_bg.fetch_add(1, Ordering::SeqCst);
                let mut req_buf = [0u8; 1024];
                let _ = stream.read(&mut req_buf);
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    large_body.len(),
                    large_body
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
        });

        let req_json = format!(r#"{{"method":"POST","url":"http://{addr}/once","body":"go"}}"#);
        let req_len = req_json.len();
        let escaped_req = req_json.replace('\\', "\\\\").replace('"', "\\\"");

        // WAT guest calls `http_request` first with small 256-byte buffer (gets `-needed`),
        // then retries with exact `needed` size at offset 1024 and writes the length to result.
        let wat = format!(
            r#"
            (module
                (import "pawsh" "http_request" (func $http (param i32 i32 i32 i32) (result i32)))
                (memory (export "memory") 2 4)
                (data (i32.const 64) "{escaped_req}")
                (func (export "run_retry") (result i32)
                    (local $r1 i32)
                    (local $needed i32)
                    (local $r2 i32)
                    ;; First call with 256-byte buffer -> must return -needed (< 0)
                    i32.const 64
                    i32.const {req_len}
                    i32.const 1024
                    i32.const 256
                    call $http
                    local.set $r1
                    local.get $r1
                    i32.const 0
                    i32.ge_s
                    if
                        i32.const -999
                        return
                    end
                    ;; Retry with exact `needed = -r1` -> must hit host cache, NOT server!
                    i32.const 0
                    local.get $r1
                    i32.sub
                    local.set $needed
                    i32.const 64
                    i32.const {req_len}
                    i32.const 1024
                    local.get $needed
                    call $http
                    local.set $r2
                    local.get $r2
                )
            )
        "#
        );

        let module = WasmModule::decode(wat.as_bytes()).unwrap();
        let i18n = Arc::new(I18nRegistry::with_core_bundles(Locale::En));
        let scope = i18n.alloc_scope();
        let mut bridge = PluginHostBridge::with_external_capabilities(
            PluginId::from("com.test.http_cache"),
            ExternalCapabilities::NETWORK_IO,
            vec!["127.0.0.1".to_string()],
            Vec::new(),
            i18n,
            scope,
        );
        bridge.set_allow_loopback_http(true);

        let mut inst = WasmInstance::instantiate(
            PluginId::from("com.test.http_cache"),
            module,
            SandboxLimits::default(),
            &mut bridge,
        )
        .unwrap();
        let out = inst.call_export("run_retry", &[], &mut bridge).unwrap();
        let written_len = out[0].as_i32().unwrap();
        assert!(
            written_len > 5_120,
            "expected full cached JSON response > 5120 bytes, got {written_len}"
        );
        server.join().unwrap();
        assert_eq!(
            hit_count.load(Ordering::SeqCst),
            1,
            "HTTP server must be hit strictly once across buffer-resize retry"
        );
    }
}
