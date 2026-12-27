//! Ergonomic, capability-gated Rust wrappers around Pawsh's `"pawsh"` WASM host imports.

use crate::abi::{bytes_to_ptr_len, call_host_read_string};
use crate::types::{
    CommandSpec, FsReadRequest, FsReadResponse, HighlightRule, HttpRequest, HttpResponse,
    KeybindingSpec, LogLevel, ScrollbackRequest, ScrollbackResponse, SdkError, StatusSegment,
    TerminalWriteRequest, ToastPayload, Tone,
};
use crate::ui::DeclarativePanel;
use alloc::collections::BTreeMap;
use alloc::string::{String, ToString};
use serde::Serialize;

#[cfg(target_arch = "wasm32")]
use crate::abi as raw;
#[cfg(not(target_arch = "wasm32"))]
use crate::abi::native_stubs as raw;

fn call_json_import<T: Serialize>(
    api: &'static str,
    payload: &T,
    invoke: impl FnOnce(i32, i32) -> i32,
) -> Result<(), SdkError> {
    let json = serde_json::to_string(payload).map_err(|e| SdkError::Serialize(e.to_string()))?;
    let (ptr, len) = bytes_to_ptr_len(json.as_bytes());
    let code = invoke(ptr, len);
    if code == 0 {
        Ok(())
    } else {
        Err(SdkError::HostCallFailed { api, code })
    }
}

/// Writes a structured log entry to Pawsh's plugin runtime log (always allowed).
pub fn log(level: LogLevel, message: &str) {
    let (ptr, len) = bytes_to_ptr_len(message.as_bytes());
    #[cfg(target_arch = "wasm32")]
    // SAFETY: `(ptr, len)` references the valid UTF-8 `message` slice for this host call.
    let _ = unsafe { raw::log(level.as_i32(), ptr, len) };
    #[cfg(not(target_arch = "wasm32"))]
    let _ = raw::log(level.as_i32(), ptr, len);
}

/// Registers a Command Palette entry (`COMMAND_PALETTE` capability).
pub fn register_command(spec: &CommandSpec) -> Result<(), SdkError> {
    call_json_import("register_command", spec, |ptr, len| {
        #[cfg(target_arch = "wasm32")]
        {
            // SAFETY: `(ptr, len)` points to valid UTF-8 JSON bytes for the duration of the call.
            unsafe { raw::register_command(ptr, len) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            raw::register_command(ptr, len)
        }
    })
}

/// Registers a keybinding for a command (`KEYBINDINGS` capability).
pub fn register_keybinding(spec: &KeybindingSpec) -> Result<(), SdkError> {
    call_json_import("register_keybinding", spec, |ptr, len| {
        #[cfg(target_arch = "wasm32")]
        {
            // SAFETY: `(ptr, len)` points to valid UTF-8 JSON bytes for the duration of the call.
            unsafe { raw::register_keybinding(ptr, len) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            raw::register_keybinding(ptr, len)
        }
    })
}

/// Creates or updates a status bar segment (`STATUS_BAR` capability).
pub fn set_status_segment(segment: &StatusSegment) -> Result<(), SdkError> {
    call_json_import("set_status_segment", segment, |ptr, len| {
        #[cfg(target_arch = "wasm32")]
        {
            // SAFETY: `(ptr, len)` points to valid UTF-8 JSON bytes for the duration of the call.
            unsafe { raw::set_status_segment(ptr, len) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            raw::set_status_segment(ptr, len)
        }
    })
}

/// Registers a terminal output highlight rule (`ROW_HIGHLIGHTER` capability).
pub fn add_highlight_rule(rule: &HighlightRule) -> Result<(), SdkError> {
    call_json_import("add_highlight_rule", rule, |ptr, len| {
        #[cfg(target_arch = "wasm32")]
        {
            // SAFETY: `(ptr, len)` points to valid UTF-8 JSON bytes for the duration of the call.
            unsafe { raw::add_highlight_rule(ptr, len) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            raw::add_highlight_rule(ptr, len)
        }
    })
}

/// Subscribes to a session lifecycle event (`SESSION_EVENTS` capability).
pub fn on_session_event(event_name: &str, handler: &str) -> Result<(), SdkError> {
    #[derive(Serialize)]
    struct Sub<'a> {
        event_name: &'a str,
        handler: &'a str,
    }
    call_json_import(
        "on_session_event",
        &Sub {
            event_name,
            handler,
        },
        |ptr, len| {
            #[cfg(target_arch = "wasm32")]
            {
                // SAFETY: `(ptr, len)` points to valid UTF-8 JSON bytes for the duration of the call.
                unsafe { raw::on_session_event(ptr, len) }
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                raw::on_session_event(ptr, len)
            }
        },
    )
}

/// Emits a non-blocking toast notification (`OVERLAY_UI` capability).
pub fn emit_toast(
    tone: Tone,
    title: Option<String>,
    message: impl Into<String>,
) -> Result<(), SdkError> {
    let payload = ToastPayload {
        tone,
        title,
        message: message.into(),
    };
    call_json_import("emit_toast", &payload, |ptr, len| {
        #[cfg(target_arch = "wasm32")]
        {
            // SAFETY: `(ptr, len)` points to valid UTF-8 JSON bytes for the duration of the call.
            unsafe { raw::emit_toast(ptr, len) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            raw::emit_toast(ptr, len)
        }
    })
}

/// Publishes or updates a declarative UI panel (`DECLARATIVE_UI` capability).
pub fn set_declarative_panel(panel: &DeclarativePanel) -> Result<(), SdkError> {
    call_json_import("set_declarative_panel", panel, |ptr, len| {
        #[cfg(target_arch = "wasm32")]
        {
            // SAFETY: `(ptr, len)` points to valid UTF-8 JSON bytes for the duration of the call.
            unsafe { raw::set_declarative_panel(ptr, len) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            raw::set_declarative_panel(ptr, len)
        }
    })
}

/// Reads bounded scrollback lines from a terminal session (`TERMINAL_READ` capability).
pub fn terminal_read_scrollback(req: &ScrollbackRequest) -> Result<ScrollbackResponse, SdkError> {
    let req_json = serde_json::to_string(req).map_err(|e| SdkError::Serialize(e.to_string()))?;
    let raw_resp = call_host_read_string(
        |dst| {
            #[cfg(target_arch = "wasm32")]
            {
                let (req_ptr, req_len) = bytes_to_ptr_len(req_json.as_bytes());
                let (dst_ptr, max_len) = bytes_to_ptr_len(dst);
                // SAFETY: Request and destination slices remain valid for this host call.
                unsafe { raw::terminal_read_scrollback(req_ptr, req_len, dst_ptr, max_len) }
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                raw::terminal_read_scrollback(req_json.as_bytes(), dst)
            }
        },
        4096,
    )
    .map_err(|code| SdkError::HostCallFailed {
        api: "terminal_read_scrollback",
        code,
    })?;
    if raw_resp.is_empty() {
        return Ok(ScrollbackResponse {
            session_id: req.session_id.clone(),
            lines: alloc::vec::Vec::new(),
        });
    }
    serde_json::from_str(&raw_resp).map_err(|e| SdkError::Deserialize(e.to_string()))
}

/// Sends text to a terminal session (`TERMINAL_WRITE` capability; respects env-isolation).
pub fn terminal_write(req: &TerminalWriteRequest) -> Result<(), SdkError> {
    call_json_import("terminal_write", req, |ptr, len| {
        #[cfg(target_arch = "wasm32")]
        {
            // SAFETY: `(ptr, len)` points to valid UTF-8 JSON bytes for the duration of the call.
            unsafe { raw::terminal_write(ptr, len) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            raw::terminal_write(ptr, len)
        }
    })
}

/// Performs a domain-allow-listed HTTPS request (`NETWORK_IO` capability).
pub fn http_request(req: &HttpRequest) -> Result<HttpResponse, SdkError> {
    let req_json = serde_json::to_string(req).map_err(|e| SdkError::Serialize(e.to_string()))?;
    let raw_resp = call_host_read_string(
        |dst| {
            #[cfg(target_arch = "wasm32")]
            {
                let (req_ptr, req_len) = bytes_to_ptr_len(req_json.as_bytes());
                let (dst_ptr, max_len) = bytes_to_ptr_len(dst);
                // SAFETY: Request and destination slices remain valid for this host call.
                unsafe { raw::http_request(req_ptr, req_len, dst_ptr, max_len) }
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                raw::http_request(req_json.as_bytes(), dst)
            }
        },
        4096,
    )
    .map_err(|code| SdkError::HostCallFailed {
        api: "http_request",
        code,
    })?;
    serde_json::from_str(&raw_resp).map_err(|e| SdkError::Deserialize(e.to_string()))
}

/// Reads a UTF-8 file inside the plugin's approved directory allow-list (`FILESYSTEM_READ`).
pub fn fs_read_file(path: impl Into<String>) -> Result<FsReadResponse, SdkError> {
    let req = FsReadRequest { path: path.into() };
    let req_json = serde_json::to_string(&req).map_err(|e| SdkError::Serialize(e.to_string()))?;
    let raw_resp = call_host_read_string(
        |dst| {
            #[cfg(target_arch = "wasm32")]
            {
                let (req_ptr, req_len) = bytes_to_ptr_len(req_json.as_bytes());
                let (dst_ptr, max_len) = bytes_to_ptr_len(dst);
                // SAFETY: Request and destination slices remain valid for this host call.
                unsafe { raw::fs_read_file(req_ptr, req_len, dst_ptr, max_len) }
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                raw::fs_read_file(req_json.as_bytes(), dst)
            }
        },
        4096,
    )
    .map_err(|code| SdkError::HostCallFailed {
        api: "fs_read_file",
        code,
    })?;
    serde_json::from_str(&raw_resp).map_err(|e| SdkError::Deserialize(e.to_string()))
}

/// Writes a JSON result string back to the Pawsh host from a command or render callback.
pub fn write_result_json(json: &str) -> Result<(), SdkError> {
    let (ptr, len) = bytes_to_ptr_len(json.as_bytes());
    let code = {
        #[cfg(target_arch = "wasm32")]
        {
            // SAFETY: `(ptr, len)` references the valid UTF-8 `json` slice for this host call.
            unsafe { raw::write_result_json(ptr, len) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            raw::write_result_json(ptr, len)
        }
    };
    if code == 0 {
        Ok(())
    } else {
        Err(SdkError::HostCallFailed {
            api: "write_result_json",
            code,
        })
    }
}

/// Returns the active Pawsh UI locale tag (e.g. `"en"` or `"zh-CN"`).
pub fn i18n_locale() -> Result<String, SdkError> {
    call_host_read_string(
        |dst| {
            #[cfg(target_arch = "wasm32")]
            {
                let (dst_ptr, max_len) = bytes_to_ptr_len(dst);
                // SAFETY: Destination slice is valid for `max_len` bytes.
                unsafe { raw::i18n_locale(dst_ptr, max_len) }
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                raw::i18n_locale(dst)
            }
        },
        32,
    )
    .map_err(|code| SdkError::HostCallFailed {
        api: "i18n_locale",
        code,
    })
}

/// Translates `key` using Pawsh's host `I18nRegistry`.
pub fn i18n_t(key: &str) -> Result<String, SdkError> {
    call_host_read_string(
        |dst| {
            #[cfg(target_arch = "wasm32")]
            {
                let (key_ptr, key_len) = bytes_to_ptr_len(key.as_bytes());
                let (dst_ptr, max_len) = bytes_to_ptr_len(dst);
                // SAFETY: Key and destination slices remain valid for this host call.
                unsafe { raw::i18n_t(key_ptr, key_len, dst_ptr, max_len) }
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                raw::i18n_t(key.as_bytes(), dst)
            }
        },
        256,
    )
    .map_err(|code| SdkError::HostCallFailed {
        api: "i18n_t",
        code,
    })
}

/// Registers plugin-scoped dynamic translations for `locale` and `namespace`.
pub fn i18n_register(
    locale: &str,
    namespace: &str,
    entries: BTreeMap<String, String>,
) -> Result<(), SdkError> {
    #[derive(Serialize)]
    struct Reg<'a> {
        locale: &'a str,
        namespace: &'a str,
        entries: BTreeMap<String, String>,
    }
    call_json_import(
        "i18n_register",
        &Reg {
            locale,
            namespace,
            entries,
        },
        |ptr, len| {
            #[cfg(target_arch = "wasm32")]
            {
                // SAFETY: `(ptr, len)` points to valid UTF-8 JSON bytes for the duration of the call.
                unsafe { raw::i18n_register(ptr, len) }
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                raw::i18n_register(ptr, len)
            }
        },
    )
}

/// Reads a string from the plugin's ephemeral key-value store.
pub fn kv_get(key: &str) -> Result<Option<String>, SdkError> {
    let val = call_host_read_string(
        |dst| {
            #[cfg(target_arch = "wasm32")]
            {
                let (key_ptr, key_len) = bytes_to_ptr_len(key.as_bytes());
                let (dst_ptr, max_len) = bytes_to_ptr_len(dst);
                // SAFETY: Key and destination slices remain valid for this host call.
                unsafe { raw::kv_get(key_ptr, key_len, dst_ptr, max_len) }
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                raw::kv_get(key.as_bytes(), dst)
            }
        },
        256,
    )
    .map_err(|code| SdkError::HostCallFailed {
        api: "kv_get",
        code,
    })?;
    Ok((!val.is_empty()).then_some(val))
}

/// Stores a key-value pair in the plugin's ephemeral key-value store.
pub fn kv_set(key: &str, value: &str) -> Result<(), SdkError> {
    let (key_ptr, key_len) = bytes_to_ptr_len(key.as_bytes());
    let (val_ptr, val_len) = bytes_to_ptr_len(value.as_bytes());
    let code = {
        #[cfg(target_arch = "wasm32")]
        {
            // SAFETY: Key and value slices are valid for the duration of the host call.
            unsafe { raw::kv_set(key_ptr, key_len, val_ptr, val_len) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            raw::kv_set(key_ptr, key_len, val_ptr, val_len)
        }
    };
    if code == 0 {
        Ok(())
    } else {
        Err(SdkError::HostCallFailed {
            api: "kv_set",
            code,
        })
    }
}
