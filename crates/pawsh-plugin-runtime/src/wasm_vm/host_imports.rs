//! `"pawsh"` host import bindings registered onto a `wasmi::Linker<WasmStoreState>`.
//!
//! Every host import accesses guest linear memory (`memory` export) safely through `wasmi`'s
//! bounds-checked `Memory::data` / `Memory::data_mut` APIs and propagates structured
//! [`RuntimeError`] values cleanly via [`WasmHostError`].

use super::{CachedHostResponse, WasmStoreState};
use crate::api::{PluginHostBridge, RuntimeError};
use std::fmt;
use wasmi::{Caller, Error, Extern, Linker, Memory};

/// Wrapper allowing [`RuntimeError`] to travel losslessly across `wasmi`'s `HostError` boundary.
#[derive(Debug)]
pub(super) struct WasmHostError(pub RuntimeError);

impl fmt::Display for WasmHostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl wasmi::errors::HostError for WasmHostError {}

fn host_err(err: RuntimeError) -> Error {
    Error::host(WasmHostError(err))
}

fn get_guest_memory(caller: &Caller<'_, WasmStoreState>) -> Result<Memory, Error> {
    match caller.get_export("memory") {
        Some(Extern::Memory(mem)) => Ok(mem),
        _ => Err(host_err(RuntimeError::WasmTrap(
            "guest module must export linear memory named 'memory'".to_string(),
        ))),
    }
}

fn read_guest_str(
    caller: &Caller<'_, WasmStoreState>,
    ptr: i32,
    len: i32,
) -> Result<String, Error> {
    let mem = get_guest_memory(caller)?;
    let data = mem.data(caller);
    let state = caller.data();
    let (Ok(start), Ok(byte_len)) = (usize::try_from(ptr), usize::try_from(len)) else {
        return Err(host_err(RuntimeError::MemoryOutOfBounds {
            plugin_id: state.plugin_id.clone(),
            offset: usize::try_from(ptr).unwrap_or(0),
            len: usize::try_from(len).unwrap_or(0),
            memory_size: data.len(),
        }));
    };
    if byte_len > state.max_string_bytes {
        return Err(host_err(RuntimeError::WasmTrap(format!(
            "string length {byte_len} exceeds sandbox limit {}",
            state.max_string_bytes
        ))));
    }
    let end = start.checked_add(byte_len).ok_or_else(|| {
        host_err(RuntimeError::MemoryOutOfBounds {
            plugin_id: state.plugin_id.clone(),
            offset: start,
            len: byte_len,
            memory_size: data.len(),
        })
    })?;
    if end > data.len() {
        return Err(host_err(RuntimeError::MemoryOutOfBounds {
            plugin_id: state.plugin_id.clone(),
            offset: start,
            len: byte_len,
            memory_size: data.len(),
        }));
    }
    std::str::from_utf8(&data[start..end])
        .map(ToString::to_string)
        .map_err(|err| {
            host_err(RuntimeError::InvalidArgument(format!(
                "invalid UTF-8 string in WASM memory: {err}"
            )))
        })
}

fn write_guest_bytes(
    caller: &mut Caller<'_, WasmStoreState>,
    dst: i32,
    max_len: i32,
    src_bytes: &[u8],
    api_name: &str,
) -> Result<i32, Error> {
    let mem = get_guest_memory(caller)?;
    let (Ok(dst_start), Ok(cap)) = (usize::try_from(dst), usize::try_from(max_len)) else {
        return Err(host_err(RuntimeError::InvalidArgument(format!(
            "negative pointer or length in {api_name}"
        ))));
    };
    let (mem_data, state) = mem.data_and_store_mut(caller);
    let dst_end = dst_start.checked_add(cap).ok_or_else(|| {
        host_err(RuntimeError::MemoryOutOfBounds {
            plugin_id: state.plugin_id.clone(),
            offset: dst_start,
            len: cap,
            memory_size: mem_data.len(),
        })
    })?;
    if dst_end > mem_data.len() {
        return Err(host_err(RuntimeError::MemoryOutOfBounds {
            plugin_id: state.plugin_id.clone(),
            offset: dst_start,
            len: cap,
            memory_size: mem_data.len(),
        }));
    }
    let src_len = i32::try_from(src_bytes.len()).map_err(|_| {
        host_err(RuntimeError::WasmTrap(format!(
            "payload length exceeds i32 range in {api_name}"
        )))
    })?;
    if src_bytes.len() > cap {
        Ok(-src_len)
    } else {
        mem_data[dst_start..dst_start + src_bytes.len()].copy_from_slice(src_bytes);
        Ok(src_len)
    }
}

fn with_bridge_mut<R>(
    caller: &mut Caller<'_, WasmStoreState>,
    f: impl FnOnce(&mut PluginHostBridge) -> Result<R, RuntimeError>,
) -> Result<R, Error> {
    let Some(bridge) = caller.data_mut().bridge.as_mut() else {
        return Err(host_err(RuntimeError::WasmTrap(
            "host bridge unavailable during WASM execution".to_string(),
        )));
    };
    f(bridge).map_err(host_err)
}

fn with_bridge<R>(
    caller: &Caller<'_, WasmStoreState>,
    f: impl FnOnce(&PluginHostBridge) -> Result<R, RuntimeError>,
) -> Result<R, Error> {
    let Some(bridge) = caller.data().bridge.as_ref() else {
        return Err(host_err(RuntimeError::WasmTrap(
            "host bridge unavailable during WASM execution".to_string(),
        )));
    };
    f(bridge).map_err(host_err)
}

fn invoke_cached_host_read_json<F>(
    caller: &mut Caller<'_, WasmStoreState>,
    api: &'static str,
    req_json: String,
    dst_ptr: i32,
    max_len: i32,
    exec: F,
) -> Result<i32, Error>
where
    F: FnOnce(&PluginHostBridge, &str) -> Result<String, RuntimeError>,
{
    let cached = caller
        .data_mut()
        .cached_host_response
        .take_if(|entry| entry.api == api && entry.req_json == req_json);

    let payload = if let Some(entry) = cached {
        entry.payload
    } else {
        let resp_json = with_bridge(caller, |bridge| exec(bridge, &req_json))?;
        resp_json.into_bytes()
    };

    let written = write_guest_bytes(caller, dst_ptr, max_len, &payload, api)?;
    if written < 0 {
        caller.data_mut().cached_host_response = Some(CachedHostResponse {
            api,
            req_json,
            payload,
        });
    }
    Ok(written)
}

/// Registers every `"pawsh"` host function onto `linker`.
pub(super) fn register_pawsh_host_imports(
    linker: &mut Linker<WasmStoreState>,
) -> Result<(), RuntimeError> {
    let map_link = |err: wasmi::errors::LinkerError| {
        RuntimeError::WasmTrap(format!("failed to link host import: {err}"))
    };

    linker
        .func_wrap(
            "pawsh",
            "log",
            |mut caller: Caller<'_, WasmStoreState>,
             level: i32,
             ptr: i32,
             len: i32|
             -> Result<i32, Error> {
                let level_str = match level {
                    0 => "trace",
                    1 => "debug",
                    3 => "warn",
                    4 => "error",
                    _ => "info",
                };
                let msg = read_guest_str(&caller, ptr, len)?;
                with_bridge_mut(&mut caller, |bridge| {
                    bridge.log(level_str, msg);
                    Ok(0)
                })
            },
        )
        .map_err(map_link)?;

    linker
        .func_wrap(
            "pawsh",
            "register_command",
            |mut caller: Caller<'_, WasmStoreState>, ptr: i32, len: i32| -> Result<i32, Error> {
                let json = read_guest_str(&caller, ptr, len)?;
                with_bridge_mut(&mut caller, |bridge| {
                    bridge.register_command_json(&json)?;
                    Ok(0)
                })
            },
        )
        .map_err(map_link)?;

    linker
        .func_wrap(
            "pawsh",
            "register_keybinding",
            |mut caller: Caller<'_, WasmStoreState>, ptr: i32, len: i32| -> Result<i32, Error> {
                let json = read_guest_str(&caller, ptr, len)?;
                with_bridge_mut(&mut caller, |bridge| {
                    bridge.register_keybinding_json(&json)?;
                    Ok(0)
                })
            },
        )
        .map_err(map_link)?;

    linker
        .func_wrap(
            "pawsh",
            "set_status_segment",
            |mut caller: Caller<'_, WasmStoreState>, ptr: i32, len: i32| -> Result<i32, Error> {
                let json = read_guest_str(&caller, ptr, len)?;
                with_bridge_mut(&mut caller, |bridge| {
                    bridge.set_status_segment_json(&json)?;
                    Ok(0)
                })
            },
        )
        .map_err(map_link)?;

    linker
        .func_wrap(
            "pawsh",
            "add_highlight_rule",
            |mut caller: Caller<'_, WasmStoreState>, ptr: i32, len: i32| -> Result<i32, Error> {
                let json = read_guest_str(&caller, ptr, len)?;
                with_bridge_mut(&mut caller, |bridge| {
                    bridge.add_highlight_rule_json(&json)?;
                    Ok(0)
                })
            },
        )
        .map_err(map_link)?;

    linker
        .func_wrap(
            "pawsh",
            "register_quick_connect",
            |mut caller: Caller<'_, WasmStoreState>, ptr: i32, len: i32| -> Result<i32, Error> {
                let json = read_guest_str(&caller, ptr, len)?;
                with_bridge_mut(&mut caller, |bridge| {
                    bridge.register_quick_connect_json(&json)?;
                    Ok(0)
                })
            },
        )
        .map_err(map_link)?;

    linker
        .func_wrap(
            "pawsh",
            "on_session_event",
            |mut caller: Caller<'_, WasmStoreState>, ptr: i32, len: i32| -> Result<i32, Error> {
                let json = read_guest_str(&caller, ptr, len)?;
                with_bridge_mut(&mut caller, |bridge| {
                    bridge.on_session_event_json(&json)?;
                    Ok(0)
                })
            },
        )
        .map_err(map_link)?;

    linker
        .func_wrap(
            "pawsh",
            "define_setting",
            |mut caller: Caller<'_, WasmStoreState>, ptr: i32, len: i32| -> Result<i32, Error> {
                let json = read_guest_str(&caller, ptr, len)?;
                with_bridge_mut(&mut caller, |bridge| {
                    bridge.define_setting_json(&json)?;
                    Ok(0)
                })
            },
        )
        .map_err(map_link)?;

    linker
        .func_wrap(
            "pawsh",
            "emit_toast",
            |mut caller: Caller<'_, WasmStoreState>, ptr: i32, len: i32| -> Result<i32, Error> {
                let json = read_guest_str(&caller, ptr, len)?;
                with_bridge_mut(&mut caller, |bridge| {
                    bridge.emit_toast_json(&json)?;
                    Ok(0)
                })
            },
        )
        .map_err(map_link)?;

    linker
        .func_wrap(
            "pawsh",
            "set_declarative_panel",
            |mut caller: Caller<'_, WasmStoreState>, ptr: i32, len: i32| -> Result<i32, Error> {
                let json = read_guest_str(&caller, ptr, len)?;
                with_bridge_mut(&mut caller, |bridge| {
                    bridge.set_declarative_panel_json(&json)?;
                    Ok(0)
                })
            },
        )
        .map_err(map_link)?;

    linker
        .func_wrap(
            "pawsh",
            "terminal_read_scrollback",
            |mut caller: Caller<'_, WasmStoreState>,
             req_ptr: i32,
             req_len: i32,
             dst_ptr: i32,
             max_len: i32|
             -> Result<i32, Error> {
                let req_json = read_guest_str(&caller, req_ptr, req_len)?;
                invoke_cached_host_read_json(
                    &mut caller,
                    "terminal_read_scrollback",
                    req_json,
                    dst_ptr,
                    max_len,
                    PluginHostBridge::terminal_read_scrollback_json,
                )
            },
        )
        .map_err(map_link)?;

    linker
        .func_wrap(
            "pawsh",
            "terminal_write",
            |caller: Caller<'_, WasmStoreState>,
             req_ptr: i32,
             req_len: i32|
             -> Result<i32, Error> {
                let req_json = read_guest_str(&caller, req_ptr, req_len)?;
                with_bridge(&caller, |bridge| {
                    bridge.terminal_write_json(&req_json)?;
                    Ok(0)
                })
            },
        )
        .map_err(map_link)?;

    linker
        .func_wrap(
            "pawsh",
            "http_request",
            |mut caller: Caller<'_, WasmStoreState>,
             req_ptr: i32,
             req_len: i32,
             dst_ptr: i32,
             max_len: i32|
             -> Result<i32, Error> {
                let req_json = read_guest_str(&caller, req_ptr, req_len)?;
                invoke_cached_host_read_json(
                    &mut caller,
                    "http_request",
                    req_json,
                    dst_ptr,
                    max_len,
                    PluginHostBridge::http_request_json,
                )
            },
        )
        .map_err(map_link)?;

    linker
        .func_wrap(
            "pawsh",
            "fs_read_file",
            |mut caller: Caller<'_, WasmStoreState>,
             req_ptr: i32,
             req_len: i32,
             dst_ptr: i32,
             max_len: i32|
             -> Result<i32, Error> {
                let req_json = read_guest_str(&caller, req_ptr, req_len)?;
                invoke_cached_host_read_json(
                    &mut caller,
                    "fs_read_file",
                    req_json,
                    dst_ptr,
                    max_len,
                    PluginHostBridge::fs_read_file_json,
                )
            },
        )
        .map_err(map_link)?;

    linker
        .func_wrap(
            "pawsh",
            "read_event_json",
            |mut caller: Caller<'_, WasmStoreState>,
             dst_ptr: i32,
             max_len: i32|
             -> Result<i32, Error> {
                let bytes = with_bridge(&caller, |bridge| {
                    Ok(bridge.event_json().as_bytes().to_vec())
                })?;
                write_guest_bytes(&mut caller, dst_ptr, max_len, &bytes, "read_event_json")
            },
        )
        .map_err(map_link)?;

    linker
        .func_wrap(
            "pawsh",
            "write_result_json",
            |mut caller: Caller<'_, WasmStoreState>, ptr: i32, len: i32| -> Result<i32, Error> {
                let json = read_guest_str(&caller, ptr, len)?;
                with_bridge_mut(&mut caller, |bridge| {
                    bridge.write_result_json(json);
                    Ok(0)
                })
            },
        )
        .map_err(map_link)?;

    linker
        .func_wrap(
            "pawsh",
            "i18n_locale",
            |mut caller: Caller<'_, WasmStoreState>,
             dst_ptr: i32,
             max_len: i32|
             -> Result<i32, Error> {
                let tag = with_bridge(&caller, |bridge| {
                    Ok(bridge.i18n_locale().as_bytes().to_vec())
                })?;
                write_guest_bytes(&mut caller, dst_ptr, max_len, &tag, "i18n_locale")
            },
        )
        .map_err(map_link)?;

    linker
        .func_wrap(
            "pawsh",
            "i18n_t",
            |mut caller: Caller<'_, WasmStoreState>,
             key_ptr: i32,
             key_len: i32,
             dst_ptr: i32,
             max_len: i32|
             -> Result<i32, Error> {
                let key = read_guest_str(&caller, key_ptr, key_len)?;
                let translated = with_bridge(&caller, |bridge| Ok(bridge.i18n_t(&key)))?;
                write_guest_bytes(
                    &mut caller,
                    dst_ptr,
                    max_len,
                    translated.as_bytes(),
                    "i18n_t",
                )
            },
        )
        .map_err(map_link)?;

    linker
        .func_wrap(
            "pawsh",
            "i18n_register",
            |mut caller: Caller<'_, WasmStoreState>, ptr: i32, len: i32| -> Result<i32, Error> {
                let json = read_guest_str(&caller, ptr, len)?;
                with_bridge_mut(&mut caller, |bridge| {
                    bridge.i18n_register_json(&json)?;
                    Ok(0)
                })
            },
        )
        .map_err(map_link)?;

    linker
        .func_wrap(
            "pawsh",
            "kv_get",
            |mut caller: Caller<'_, WasmStoreState>,
             key_ptr: i32,
             key_len: i32,
             dst_ptr: i32,
             max_len: i32|
             -> Result<i32, Error> {
                let key = read_guest_str(&caller, key_ptr, key_len)?;
                let val_bytes = with_bridge(&caller, |bridge| {
                    Ok(bridge.kv_get(&key).unwrap_or("").as_bytes().to_vec())
                })?;
                write_guest_bytes(&mut caller, dst_ptr, max_len, &val_bytes, "kv_get")
            },
        )
        .map_err(map_link)?;

    linker
        .func_wrap(
            "pawsh",
            "kv_set",
            |mut caller: Caller<'_, WasmStoreState>,
             key_ptr: i32,
             key_len: i32,
             val_ptr: i32,
             val_len: i32|
             -> Result<i32, Error> {
                let key = read_guest_str(&caller, key_ptr, key_len)?;
                let val = read_guest_str(&caller, val_ptr, val_len)?;
                with_bridge_mut(&mut caller, |bridge| {
                    bridge.kv_set(key, val)?;
                    Ok(0)
                })
            },
        )
        .map_err(map_link)?;

    Ok(())
}
