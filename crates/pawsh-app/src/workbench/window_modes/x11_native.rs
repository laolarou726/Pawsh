// Linux X11 Runtime-Loaded `libxcb.so.1` EWMH & Geometry Helpers (Zero Link Dependency)

use super::f64_to_i32;
use gpui_kit::{Bounds, Pixels, Window};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use std::ffi::{c_char, c_int, c_void};
use std::sync::OnceLock;

const RTLD_LAZY: c_int = 1;
const XCB_CONFIG_WINDOW_X: u16 = 1 << 0;
const XCB_CONFIG_WINDOW_Y: u16 = 1 << 1;
const XCB_CONFIG_WINDOW_WIDTH: u16 = 1 << 2;
const XCB_CONFIG_WINDOW_HEIGHT: u16 = 1 << 3;
const XCB_CLIENT_MESSAGE: u8 = 33;
const XCB_EVENT_MASK_SUBSTRUCTURE_NOTIFY: u32 = 1 << 19;
const XCB_EVENT_MASK_SUBSTRUCTURE_REDIRECT: u32 = 1 << 20;
const NET_WM_STATE_REMOVE: u32 = 0;
const NET_WM_STATE_ADD: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy)]
struct XcbCookie {
    sequence: u32,
}

#[repr(C)]
struct XcbInternAtomReply {
    _response_type: u8,
    _pad0: u8,
    _sequence: u16,
    _length: u32,
    atom: u32,
}

#[repr(C)]
struct XcbGetGeometryReply {
    _response_type: u8,
    _depth: u8,
    _sequence: u16,
    _length: u32,
    root: u32,
    _x: i16,
    _y: i16,
    _width: u16,
    _height: u16,
    _border_width: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct XcbClientMessageEvent {
    response_type: u8,
    format: u8,
    sequence: u16,
    window: u32,
    type_: u32,
    data: [u32; 5],
}

#[cfg_attr(target_os = "linux", link(name = "dl"))]
unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

unsafe extern "C" {
    fn free(ptr: *mut c_void);
}

struct XcbLib {
    intern_atom: unsafe extern "C" fn(*mut c_void, u8, u16, *const c_char) -> XcbCookie,
    intern_atom_reply:
        unsafe extern "C" fn(*mut c_void, XcbCookie, *mut *mut c_void) -> *mut XcbInternAtomReply,
    get_geometry: unsafe extern "C" fn(*mut c_void, u32) -> XcbCookie,
    get_geometry_reply:
        unsafe extern "C" fn(*mut c_void, XcbCookie, *mut *mut c_void) -> *mut XcbGetGeometryReply,
    configure_window: unsafe extern "C" fn(*mut c_void, u32, u16, *const c_void) -> XcbCookie,
    map_window: unsafe extern "C" fn(*mut c_void, u32) -> XcbCookie,
    unmap_window: unsafe extern "C" fn(*mut c_void, u32) -> XcbCookie,
    send_event: unsafe extern "C" fn(*mut c_void, u8, u32, u32, *const c_char) -> XcbCookie,
    flush: unsafe extern "C" fn(*mut c_void) -> c_int,
}

static XCB_LIB: OnceLock<Option<XcbLib>> = OnceLock::new();

fn xcb_lib() -> Option<&'static XcbLib> {
    XCB_LIB
        .get_or_init(|| {
            // SAFETY: Dynamically loads `libxcb.so.1` (kept loaded for process lifetime).
            let handle = unsafe { dlopen(c"libxcb.so.1".as_ptr(), RTLD_LAZY) };
            if handle.is_null() {
                return None;
            }
            macro_rules! sym {
                ($name:literal, $ty:ty) => {{
                    // SAFETY: Valid `dlopen` handle and NUL-terminated C symbol name.
                    let ptr = unsafe { dlsym(handle, $name.as_ptr()) };
                    if ptr.is_null() {
                        return None;
                    }
                    // SAFETY: Symbol matches the exact `libxcb` C ABI signature.
                    unsafe { std::mem::transmute::<*mut c_void, $ty>(ptr) }
                }};
            }
            Some(XcbLib {
                intern_atom: sym!(
                    c"xcb_intern_atom",
                    unsafe extern "C" fn(*mut c_void, u8, u16, *const c_char) -> XcbCookie
                ),
                intern_atom_reply: sym!(
                    c"xcb_intern_atom_reply",
                    unsafe extern "C" fn(
                        *mut c_void,
                        XcbCookie,
                        *mut *mut c_void,
                    ) -> *mut XcbInternAtomReply
                ),
                get_geometry: sym!(
                    c"xcb_get_geometry",
                    unsafe extern "C" fn(*mut c_void, u32) -> XcbCookie
                ),
                get_geometry_reply: sym!(
                    c"xcb_get_geometry_reply",
                    unsafe extern "C" fn(
                        *mut c_void,
                        XcbCookie,
                        *mut *mut c_void,
                    ) -> *mut XcbGetGeometryReply
                ),
                configure_window: sym!(
                    c"xcb_configure_window",
                    unsafe extern "C" fn(*mut c_void, u32, u16, *const c_void) -> XcbCookie
                ),
                map_window: sym!(
                    c"xcb_map_window",
                    unsafe extern "C" fn(*mut c_void, u32) -> XcbCookie
                ),
                unmap_window: sym!(
                    c"xcb_unmap_window",
                    unsafe extern "C" fn(*mut c_void, u32) -> XcbCookie
                ),
                send_event: sym!(
                    c"xcb_send_event",
                    unsafe extern "C" fn(*mut c_void, u8, u32, u32, *const c_char) -> XcbCookie
                ),
                flush: sym!(c"xcb_flush", unsafe extern "C" fn(*mut c_void) -> c_int),
            })
        })
        .as_ref()
}

pub fn resolve_xcb_handles(window: &Window) -> Option<(usize, u32)> {
    let win_h = HasWindowHandle::window_handle(window).ok()?;
    let disp_h = HasDisplayHandle::display_handle(window).ok()?;
    let RawWindowHandle::Xcb(xcb_win) = win_h.as_raw() else {
        return None;
    };
    let RawDisplayHandle::Xcb(xcb_disp) = disp_h.as_raw() else {
        return None;
    };
    let conn = xcb_disp.connection?;
    Some((conn.as_ptr() as usize, xcb_win.window.get()))
}

/// # Safety
/// `conn` must be a valid, live `xcb_connection_t*` for the duration of the call.
unsafe fn intern_atom(xcb: &XcbLib, conn: *mut c_void, name: &str) -> u32 {
    let Ok(len) = u16::try_from(name.len()) else {
        return 0;
    };
    // SAFETY: `conn` is a live `xcb_connection_t*` and `name.as_ptr()` is valid for `len` bytes.
    let cookie = unsafe { (xcb.intern_atom)(conn, 0, len, name.as_ptr().cast::<c_char>()) };
    let mut err: *mut c_void = std::ptr::null_mut();
    // SAFETY: Waits for `xcb_intern_atom` reply and frees the malloc'd reply buffer.
    let reply = unsafe { (xcb.intern_atom_reply)(conn, cookie, &raw mut err) };
    if !err.is_null() {
        // SAFETY: XCB allocates error structs with `malloc`.
        unsafe { free(err) };
    }
    if reply.is_null() {
        return 0;
    }
    // SAFETY: `reply` is non-null and initialized by `libxcb`.
    let atom = unsafe { (*reply).atom };
    // SAFETY: XCB allocates reply structs with `malloc`.
    unsafe { free(reply.cast::<c_void>()) };
    atom
}

/// # Safety
/// `conn` must be a valid, live `xcb_connection_t*` for the duration of the call.
unsafe fn root_window_of(xcb: &XcbLib, conn: *mut c_void, x_window: u32) -> Option<u32> {
    // SAFETY: Queries geometry of `x_window` on live `conn` to read its root window ID.
    let cookie = unsafe { (xcb.get_geometry)(conn, x_window) };
    let mut err: *mut c_void = std::ptr::null_mut();
    // SAFETY: Waits for `xcb_get_geometry` reply.
    let reply = unsafe { (xcb.get_geometry_reply)(conn, cookie, &raw mut err) };
    if !err.is_null() {
        // SAFETY: XCB error struct freed via `free`.
        unsafe { free(err) };
    }
    if reply.is_null() {
        return None;
    }
    // SAFETY: `reply` is non-null and initialized by `libxcb`.
    let root = unsafe { (*reply).root };
    // SAFETY: XCB reply struct freed via `free`.
    unsafe { free(reply.cast::<c_void>()) };
    Some(root)
}

struct XcbTarget<'a> {
    xcb: &'a XcbLib,
    conn: *mut c_void,
    root: u32,
    x_window: u32,
}

/// # Safety
/// `target.conn` must be a valid, live `xcb_connection_t*` for the duration of the call.
unsafe fn send_wm_state(target: &XcbTarget<'_>, net_wm_state: u32, action: u32, atoms: (u32, u32)) {
    if net_wm_state == 0 || (atoms.0 == 0 && atoms.1 == 0) {
        return;
    }
    let ev = XcbClientMessageEvent {
        response_type: XCB_CLIENT_MESSAGE,
        format: 32,
        sequence: 0,
        window: target.x_window,
        type_: net_wm_state,
        data: [action, atoms.0, atoms.1, 1, 0],
    };
    // SAFETY: `ev` is an exact 32-byte X11 `ClientMessage` struct sent to `root`.
    unsafe {
        let _ = (target.xcb.send_event)(
            target.conn,
            0,
            target.root,
            XCB_EVENT_MASK_SUBSTRUCTURE_REDIRECT | XCB_EVENT_MASK_SUBSTRUCTURE_NOTIFY,
            (&raw const ev).cast::<c_char>(),
        );
    }
}

/// # Safety
/// `target.conn` must be a valid, live `xcb_connection_t*` for the duration of the call.
unsafe fn send_active_window(target: &XcbTarget<'_>, net_active_window: u32) {
    if net_active_window == 0 {
        return;
    }
    let ev = XcbClientMessageEvent {
        response_type: XCB_CLIENT_MESSAGE,
        format: 32,
        sequence: 0,
        window: target.x_window,
        type_: net_active_window,
        data: [1, 0, 0, 0, 0],
    };
    // SAFETY: `ev` is an exact 32-byte X11 `ClientMessage` struct sent to `root`.
    unsafe {
        let _ = (target.xcb.send_event)(
            target.conn,
            0,
            target.root,
            XCB_EVENT_MASK_SUBSTRUCTURE_REDIRECT | XCB_EVENT_MASK_SUBSTRUCTURE_NOTIFY,
            (&raw const ev).cast::<c_char>(),
        );
    }
}

/// # Safety
/// `conn` must be a valid, live `xcb_connection_t*` for the duration of the call.
unsafe fn configure_bounds(
    xcb: &XcbLib,
    conn: *mut c_void,
    x_window: u32,
    bounds: Bounds<Pixels>,
    scale: f32,
) {
    let s = if scale.is_finite() && scale > 0.25 {
        f64::from(scale)
    } else {
        1.0
    };
    let x = f64_to_i32((f64::from(f32::from(bounds.origin.x)) * s).round());
    let y = f64_to_i32((f64::from(f32::from(bounds.origin.y)) * s).round());
    let w = f64_to_i32((f64::from(f32::from(bounds.size.width)) * s).round()).max(320);
    let h = f64_to_i32((f64::from(f32::from(bounds.size.height)) * s).round()).max(180);
    let values: [u32; 4] = [
        x.cast_unsigned(),
        y.cast_unsigned(),
        w.cast_unsigned(),
        h.cast_unsigned(),
    ];
    // SAFETY: `values` holds 4 `u32` words matching `X | Y | WIDTH | HEIGHT` mask order.
    unsafe {
        let _ = (xcb.configure_window)(
            conn,
            x_window,
            XCB_CONFIG_WINDOW_X
                | XCB_CONFIG_WINDOW_Y
                | XCB_CONFIG_WINDOW_WIDTH
                | XCB_CONFIG_WINDOW_HEIGHT,
            values.as_ptr().cast::<c_void>(),
        );
    }
}

pub fn set_always_on_top_deferred(conn_addr: usize, x_window: u32, enabled: bool) -> bool {
    let Some(xcb) = xcb_lib() else {
        return false;
    };
    let conn = conn_addr as *mut c_void;
    if conn.is_null() {
        return false;
    }
    // SAFETY: Runs deferred on GPUI's main thread while the X11 window is alive.
    unsafe {
        let Some(root) = root_window_of(xcb, conn, x_window) else {
            return false;
        };
        let target = XcbTarget {
            xcb,
            conn,
            root,
            x_window,
        };
        let net_wm_state = intern_atom(xcb, conn, "_NET_WM_STATE");
        let above = intern_atom(xcb, conn, "_NET_WM_STATE_ABOVE");
        let action = if enabled {
            NET_WM_STATE_ADD
        } else {
            NET_WM_STATE_REMOVE
        };
        send_wm_state(&target, net_wm_state, action, (above, 0));
        let _ = (xcb.flush)(conn);
        true
    }
}

pub fn apply_quake_deferred(
    conn_addr: usize,
    x_window: u32,
    bounds: Bounds<Pixels>,
    scale: f32,
    visible: bool,
) {
    let Some(xcb) = xcb_lib() else {
        return;
    };
    let conn = conn_addr as *mut c_void;
    if conn.is_null() {
        return;
    }
    // SAFETY: Runs deferred on GPUI's main thread while the X11 window is alive.
    unsafe {
        if !visible {
            let _ = (xcb.unmap_window)(conn, x_window);
            let _ = (xcb.flush)(conn);
            return;
        }
        let _ = (xcb.map_window)(conn, x_window);
        if let Some(root) = root_window_of(xcb, conn, x_window) {
            let target = XcbTarget {
                xcb,
                conn,
                root,
                x_window,
            };
            let net_wm_state = intern_atom(xcb, conn, "_NET_WM_STATE");
            let max_v = intern_atom(xcb, conn, "_NET_WM_STATE_MAXIMIZED_VERT");
            let max_h = intern_atom(xcb, conn, "_NET_WM_STATE_MAXIMIZED_HORZ");
            let hidden = intern_atom(xcb, conn, "_NET_WM_STATE_HIDDEN");
            let above = intern_atom(xcb, conn, "_NET_WM_STATE_ABOVE");
            let sticky = intern_atom(xcb, conn, "_NET_WM_STATE_STICKY");
            let active = intern_atom(xcb, conn, "_NET_ACTIVE_WINDOW");

            send_wm_state(&target, net_wm_state, NET_WM_STATE_REMOVE, (max_v, max_h));
            send_wm_state(&target, net_wm_state, NET_WM_STATE_REMOVE, (hidden, 0));
            send_wm_state(&target, net_wm_state, NET_WM_STATE_ADD, (above, sticky));
            configure_bounds(xcb, conn, x_window, bounds, scale);
            send_active_window(&target, active);
        } else {
            configure_bounds(xcb, conn, x_window, bounds, scale);
        }
        let _ = (xcb.flush)(conn);
    }
}

pub fn restore_normal_deferred(
    conn_addr: usize,
    x_window: u32,
    bounds: Bounds<Pixels>,
    scale: f32,
    always_on_top: bool,
) {
    let Some(xcb) = xcb_lib() else {
        return;
    };
    let conn = conn_addr as *mut c_void;
    if conn.is_null() {
        return;
    }
    // SAFETY: Runs deferred on GPUI's main thread while the X11 window is alive.
    unsafe {
        let _ = (xcb.map_window)(conn, x_window);
        if let Some(root) = root_window_of(xcb, conn, x_window) {
            let target = XcbTarget {
                xcb,
                conn,
                root,
                x_window,
            };
            let net_wm_state = intern_atom(xcb, conn, "_NET_WM_STATE");
            let above = intern_atom(xcb, conn, "_NET_WM_STATE_ABOVE");
            let sticky = intern_atom(xcb, conn, "_NET_WM_STATE_STICKY");
            let active = intern_atom(xcb, conn, "_NET_ACTIVE_WINDOW");

            send_wm_state(
                &target,
                net_wm_state,
                NET_WM_STATE_REMOVE,
                (sticky, if always_on_top { 0 } else { above }),
            );
            if always_on_top {
                send_wm_state(&target, net_wm_state, NET_WM_STATE_ADD, (above, 0));
            }
            configure_bounds(xcb, conn, x_window, bounds, scale);
            send_active_window(&target, active);
        } else {
            configure_bounds(xcb, conn, x_window, bounds, scale);
        }
        let _ = (xcb.flush)(conn);
    }
}
