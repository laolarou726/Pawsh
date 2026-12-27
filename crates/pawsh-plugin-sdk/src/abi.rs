//! Low-level linear-memory WASM ABI bindings (`"pawsh"` host import module) and guest
//! allocator helpers (`pawsh_alloc` / `pawsh_dealloc` / `pawsh_plugin_abi_version`).

use alloc::alloc::{Layout, alloc, dealloc};
use alloc::string::String;

/// Guest allocator helper exported as `pawsh_alloc` by `export_plugin!`.
///
/// Allocates `size` bytes with 1-byte alignment in linear memory so the Pawsh host can write
/// UTF-8 JSON payloads before invoking guest callbacks. Returns `0` when `size <= 0`.
pub fn guest_alloc(size: i32) -> i32 {
    let Ok(byte_len) = usize::try_from(size) else {
        return 0;
    };
    if byte_len == 0 {
        return 0;
    }
    let Ok(layout) = Layout::from_size_align(byte_len, 1) else {
        return 0;
    };
    // SAFETY: `byte_len > 0` and alignment is 1, satisfying `GlobalAlloc::alloc` preconditions.
    let ptr = unsafe { alloc(layout) };
    if ptr.is_null() {
        return 0;
    }
    i32::try_from(ptr as usize).unwrap_or(0)
}

/// Guest deallocator helper exported as `pawsh_dealloc` by `export_plugin!`.
///
/// # Safety
/// `ptr` must have been returned by [`guest_alloc`] with the exact same `size` and not yet freed.
pub unsafe fn guest_dealloc(ptr: i32, size: i32) {
    let (Ok(addr), Ok(byte_len)) = (usize::try_from(ptr), usize::try_from(size)) else {
        return;
    };
    if addr == 0 || byte_len == 0 {
        return;
    }
    let Ok(layout) = Layout::from_size_align(byte_len, 1) else {
        return;
    };
    // SAFETY: Caller guarantees `ptr` came from `guest_alloc(size)` with alignment 1.
    unsafe { dealloc(addr as *mut u8, layout) };
}

/// Reads a UTF-8 string slice from a guest linear-memory `(ptr, len)` pair passed by the host.
///
/// # Safety
/// `ptr..ptr+len` must point to valid readable bytes in guest memory for the duration of this call.
pub unsafe fn read_guest_utf8(ptr: i32, len: i32) -> Option<String> {
    let (Ok(addr), Ok(byte_len)) = (usize::try_from(ptr), usize::try_from(len)) else {
        return None;
    };
    if byte_len == 0 {
        return Some(String::new());
    }
    if addr == 0 {
        return None;
    }
    // SAFETY: Caller guarantees `addr..addr+byte_len` is valid initialized memory.
    let slice = unsafe { core::slice::from_raw_parts(addr as *const u8, byte_len) };
    core::str::from_utf8(slice).ok().map(String::from)
}

/// Converts a slice's pointer and length into `(ptr: i32, len: i32)` for WASM32 host calls.
pub fn bytes_to_ptr_len(bytes: &[u8]) -> (i32, i32) {
    let ptr = i32::try_from(bytes.as_ptr() as usize).unwrap_or(0);
    let len = i32::try_from(bytes.len()).unwrap_or(0);
    (ptr, len)
}

/// Executes a host call that writes variable-length UTF-8 bytes into a caller-supplied mutable
/// byte buffer, retrying once with the exact required length when the host returns `-needed_len`.
pub fn call_host_read_string<F>(mut invoke: F, initial_cap: usize) -> Result<String, i32>
where
    F: FnMut(&mut [u8]) -> i32,
{
    let cap = initial_cap.max(64);
    let mut buf = alloc::vec![0u8; cap];
    let written = invoke(&mut buf);
    if written >= 0 {
        let used = usize::try_from(written).unwrap_or(0).min(buf.len());
        buf.truncate(used);
        return String::from_utf8(buf).map_err(|_| -1);
    }
    if written == i32::MIN {
        return Err(written);
    }
    let needed = usize::try_from(-written).unwrap_or(0);
    if needed == 0 || needed > 4 * 1024 * 1024 {
        return Err(written);
    }
    buf.resize(needed, 0u8);
    let written2 = invoke(&mut buf);
    if written2 < 0 {
        return Err(written2);
    }
    let used = usize::try_from(written2).unwrap_or(0).min(buf.len());
    buf.truncate(used);
    String::from_utf8(buf).map_err(|_| -1)
}

// SAFETY: Every signature below matches the `"pawsh"` linear-memory host import table
// registered by `pawsh-plugin-runtime::wasm_vm::host_imports` (validated at `wasmi` link time).
#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "pawsh")]
unsafe extern "C" {
    pub fn log(level: i32, ptr: i32, len: i32) -> i32;
    pub fn register_command(ptr: i32, len: i32) -> i32;
    pub fn register_keybinding(ptr: i32, len: i32) -> i32;
    pub fn set_status_segment(ptr: i32, len: i32) -> i32;
    pub fn add_highlight_rule(ptr: i32, len: i32) -> i32;
    pub fn register_quick_connect(ptr: i32, len: i32) -> i32;
    pub fn on_session_event(ptr: i32, len: i32) -> i32;
    pub fn define_setting(ptr: i32, len: i32) -> i32;
    pub fn emit_toast(ptr: i32, len: i32) -> i32;
    pub fn set_declarative_panel(ptr: i32, len: i32) -> i32;
    pub fn terminal_read_scrollback(req_ptr: i32, req_len: i32, dst_ptr: i32, max_len: i32) -> i32;
    pub fn terminal_write(req_ptr: i32, req_len: i32) -> i32;
    pub fn http_request(req_ptr: i32, req_len: i32, dst_ptr: i32, max_len: i32) -> i32;
    pub fn fs_read_file(req_ptr: i32, req_len: i32, dst_ptr: i32, max_len: i32) -> i32;
    pub fn read_event_json(dst_ptr: i32, max_len: i32) -> i32;
    pub fn write_result_json(ptr: i32, len: i32) -> i32;
    pub fn i18n_locale(dst_ptr: i32, max_len: i32) -> i32;
    pub fn i18n_t(key_ptr: i32, key_len: i32, dst_ptr: i32, max_len: i32) -> i32;
    pub fn i18n_register(ptr: i32, len: i32) -> i32;
    pub fn kv_get(key_ptr: i32, key_len: i32, dst_ptr: i32, max_len: i32) -> i32;
    pub fn kv_set(key_ptr: i32, key_len: i32, val_ptr: i32, val_len: i32) -> i32;
}

/// Native host stubs so plugin crates using `pawsh-plugin-sdk` compile and run `cargo test`
/// cleanly on non-`wasm32` hosts without unresolved extern symbols.
#[cfg(not(target_arch = "wasm32"))]
pub mod native_stubs {
    pub fn log(_level: i32, _ptr: i32, _len: i32) -> i32 {
        0
    }
    pub fn register_command(_ptr: i32, _len: i32) -> i32 {
        0
    }
    pub fn register_keybinding(_ptr: i32, _len: i32) -> i32 {
        0
    }
    pub fn set_status_segment(_ptr: i32, _len: i32) -> i32 {
        0
    }
    pub fn add_highlight_rule(_ptr: i32, _len: i32) -> i32 {
        0
    }
    pub fn register_quick_connect(_ptr: i32, _len: i32) -> i32 {
        0
    }
    pub fn on_session_event(_ptr: i32, _len: i32) -> i32 {
        0
    }
    pub fn define_setting(_ptr: i32, _len: i32) -> i32 {
        0
    }
    pub fn emit_toast(_ptr: i32, _len: i32) -> i32 {
        0
    }
    pub fn set_declarative_panel(_ptr: i32, _len: i32) -> i32 {
        0
    }
    pub fn terminal_read_scrollback(_req: &[u8], _dst: &mut [u8]) -> i32 {
        0
    }
    pub fn terminal_write(_ptr: i32, _len: i32) -> i32 {
        0
    }
    pub fn http_request(_req: &[u8], _dst: &mut [u8]) -> i32 {
        0
    }
    pub fn fs_read_file(_req: &[u8], _dst: &mut [u8]) -> i32 {
        0
    }
    pub fn write_result_json(_ptr: i32, _len: i32) -> i32 {
        0
    }
    pub fn i18n_locale(_dst: &mut [u8]) -> i32 {
        0
    }
    pub fn i18n_t(_key: &[u8], _dst: &mut [u8]) -> i32 {
        0
    }
    pub fn i18n_register(_ptr: i32, _len: i32) -> i32 {
        0
    }
    pub fn kv_get(_key: &[u8], _dst: &mut [u8]) -> i32 {
        0
    }
    pub fn kv_set(_ptr: i32, _len: i32, _val_ptr: i32, _val_len: i32) -> i32 {
        0
    }
}
