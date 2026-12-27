// macOS AppKit Native Quake & Window Mode Helpers (ABI-safe on both aarch64 & x86_64)

use super::{
    MACOS_COLLECTION_BEHAVIOR_UNSET, MACOS_FLOATING_WINDOW_LEVEL, QUAKE_MIN_LOGICAL_HEIGHT,
    QUAKE_MIN_LOGICAL_WIDTH, compute_macos_quake_nsrect, macos_window_level,
};
use gpui_kit::Window;
use pawsh_config::{QuakeMonitor, QuakeSettings, WindowBoundsState};
use pawsh_ui::window_chrome::{MIN_WINDOW_HEIGHT, MIN_WINDOW_WIDTH};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::ffi::{CStr, c_char, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

type ObjcId = *mut c_void;
type ObjcClass = *mut c_void;
type ObjcSel = *mut c_void;

const NS_COLLECTION_CAN_JOIN_ALL_SPACES: usize = 1 << 0;
const NS_COLLECTION_MOVE_TO_ACTIVE_SPACE: usize = 1 << 1;
const NS_COLLECTION_FULL_SCREEN_AUXILIARY: usize = 1 << 8;
const NS_WINDOW_STYLE_FULL_SCREEN: usize = 1 << 14;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct NSPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct NSSize {
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct NSRect {
    origin: NSPoint,
    size: NSSize,
}

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> ObjcClass;
    fn sel_registerName(name: *const c_char) -> ObjcSel;
    fn objc_msgSend();
    #[cfg(target_arch = "x86_64")]
    fn objc_msgSend_stret();
}

/// Calls a zero-argument Objective-C method returning `NSRect` using the exact Apple ABI
/// (`objc_msgSend_stret` on x86_64, `objc_msgSend` on aarch64).
///
/// # Safety
/// Must be called on the AppKit main thread with a valid Objective-C receiver `obj` and a
/// registered selector `sel` returning `NSRect`.
unsafe fn msg_send_rect(obj: ObjcId, sel: ObjcSel) -> NSRect {
    #[cfg(target_arch = "x86_64")]
    {
        let raw: unsafe extern "C" fn() = objc_msgSend_stret;
        // SAFETY: On x86_64, 32-byte `NSRect` returns use the hidden sret pointer ABI.
        let func = unsafe {
            std::mem::transmute::<
                unsafe extern "C" fn(),
                unsafe extern "C" fn(*mut NSRect, ObjcId, ObjcSel),
            >(raw)
        };
        let mut out = NSRect::default();
        // SAFETY: `obj` and `sel` are valid Objective-C receiver/selector on main thread.
        unsafe { func(&raw mut out, obj, sel) };
        out
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let raw: unsafe extern "C" fn() = objc_msgSend;
        // SAFETY: On aarch64, `NSRect` is a 4-double HFA returned directly in floating registers.
        let func = unsafe {
            std::mem::transmute::<
                unsafe extern "C" fn(),
                unsafe extern "C" fn(ObjcId, ObjcSel) -> NSRect,
            >(raw)
        };
        // SAFETY: `obj` and `sel` are valid Objective-C receiver/selector on main thread.
        unsafe { func(obj, sel) }
    }
}

/// # Safety
/// Must be called on the AppKit main thread with a live receiver `obj` and a registered selector
/// `sel` returning `id`.
unsafe fn msg_send_id(obj: ObjcId, sel: ObjcSel) -> ObjcId {
    let raw: unsafe extern "C" fn() = objc_msgSend;
    // SAFETY: Exact non-variadic `extern "C"` signature for `(id, SEL) -> id`.
    let func = unsafe {
        std::mem::transmute::<unsafe extern "C" fn(), unsafe extern "C" fn(ObjcId, ObjcSel) -> ObjcId>(
            raw,
        )
    };
    // SAFETY: Caller supplies live `obj` and registered `sel`.
    unsafe { func(obj, sel) }
}

/// # Safety
/// Must be called on the AppKit main thread with a live receiver `obj` and a registered selector
/// `sel` returning `NSUInteger`.
unsafe fn msg_send_usize(obj: ObjcId, sel: ObjcSel) -> usize {
    let raw: unsafe extern "C" fn() = objc_msgSend;
    // SAFETY: Exact non-variadic `extern "C"` signature for `(id, SEL) -> NSUInteger`.
    let func = unsafe {
        std::mem::transmute::<unsafe extern "C" fn(), unsafe extern "C" fn(ObjcId, ObjcSel) -> usize>(
            raw,
        )
    };
    // SAFETY: Caller supplies live `obj` and registered `sel`.
    unsafe { func(obj, sel) }
}

/// # Safety
/// Must be called on the AppKit main thread with a live receiver `obj` and a registered selector
/// `sel` returning `BOOL`.
unsafe fn msg_send_bool(obj: ObjcId, sel: ObjcSel) -> bool {
    let raw: unsafe extern "C" fn() = objc_msgSend;
    // SAFETY: Exact non-variadic `extern "C"` signature for `(id, SEL) -> BOOL (i8)`.
    let func = unsafe {
        std::mem::transmute::<unsafe extern "C" fn(), unsafe extern "C" fn(ObjcId, ObjcSel) -> i8>(
            raw,
        )
    };
    // SAFETY: Caller supplies live `obj` and registered `sel`.
    unsafe { func(obj, sel) != 0 }
}

/// # Safety
/// Must be called on the AppKit main thread with a live receiver `obj` and a registered selector
/// `sel` returning `NSPoint`.
unsafe fn msg_send_point(obj: ObjcId, sel: ObjcSel) -> NSPoint {
    let raw: unsafe extern "C" fn() = objc_msgSend;
    // SAFETY: 16-byte `NSPoint` is returned in registers on both x86_64 and aarch64.
    let func = unsafe {
        std::mem::transmute::<
            unsafe extern "C" fn(),
            unsafe extern "C" fn(ObjcId, ObjcSel) -> NSPoint,
        >(raw)
    };
    // SAFETY: Caller supplies live `obj` and registered `sel`.
    unsafe { func(obj, sel) }
}

/// # Safety
/// Must be called on the AppKit main thread with a live receiver `obj`, a registered selector
/// `sel` taking one `id` argument, and a valid Objective-C object pointer `arg` (or nil).
unsafe fn msg_send_void_id(obj: ObjcId, sel: ObjcSel, arg: ObjcId) {
    let raw: unsafe extern "C" fn() = objc_msgSend;
    // SAFETY: Exact non-variadic `extern "C"` signature for `(id, SEL, id) -> void`.
    let func = unsafe {
        std::mem::transmute::<unsafe extern "C" fn(), unsafe extern "C" fn(ObjcId, ObjcSel, ObjcId)>(
            raw,
        )
    };
    // SAFETY: Caller supplies live `obj` and registered `sel`.
    unsafe { func(obj, sel, arg) };
}

/// # Safety
/// Must be called on the AppKit main thread with a live receiver `obj` and a registered selector
/// `sel` taking one `NSInteger` argument.
unsafe fn msg_send_void_isize(obj: ObjcId, sel: ObjcSel, arg: isize) {
    let raw: unsafe extern "C" fn() = objc_msgSend;
    // SAFETY: Exact non-variadic `extern "C"` signature for `(id, SEL, NSInteger) -> void`.
    let func = unsafe {
        std::mem::transmute::<unsafe extern "C" fn(), unsafe extern "C" fn(ObjcId, ObjcSel, isize)>(
            raw,
        )
    };
    // SAFETY: Caller supplies live `obj` and registered `sel`.
    unsafe { func(obj, sel, arg) };
}

/// # Safety
/// Must be called on the AppKit main thread with a live receiver `obj` and a registered selector
/// `sel` taking one `NSUInteger` argument.
unsafe fn msg_send_void_usize(obj: ObjcId, sel: ObjcSel, arg: usize) {
    let raw: unsafe extern "C" fn() = objc_msgSend;
    // SAFETY: Exact non-variadic `extern "C"` signature for `(id, SEL, NSUInteger) -> void`.
    let func = unsafe {
        std::mem::transmute::<unsafe extern "C" fn(), unsafe extern "C" fn(ObjcId, ObjcSel, usize)>(
            raw,
        )
    };
    // SAFETY: Caller supplies live `obj` and registered `sel`.
    unsafe { func(obj, sel, arg) };
}

/// # Safety
/// Must be called on the AppKit main thread with a live receiver `obj` and a registered selector
/// `sel` taking one `BOOL` argument.
unsafe fn msg_send_void_bool(obj: ObjcId, sel: ObjcSel, arg: bool) {
    let raw: unsafe extern "C" fn() = objc_msgSend;
    // SAFETY: Exact non-variadic `extern "C"` signature for `(id, SEL, BOOL) -> void`.
    let func = unsafe {
        std::mem::transmute::<unsafe extern "C" fn(), unsafe extern "C" fn(ObjcId, ObjcSel, i8)>(
            raw,
        )
    };
    // SAFETY: Caller supplies live `obj` and registered `sel`.
    unsafe { func(obj, sel, i8::from(arg)) };
}

/// # Safety
/// Must be called on the AppKit main thread with a live receiver `obj` and a registered selector
/// `sel` taking one `NSSize` argument.
unsafe fn msg_send_void_size(obj: ObjcId, sel: ObjcSel, arg: NSSize) {
    let raw: unsafe extern "C" fn() = objc_msgSend;
    // SAFETY: Exact non-variadic `extern "C"` signature for `(id, SEL, NSSize) -> void`.
    let func = unsafe {
        std::mem::transmute::<unsafe extern "C" fn(), unsafe extern "C" fn(ObjcId, ObjcSel, NSSize)>(
            raw,
        )
    };
    // SAFETY: Caller supplies live `obj` and registered `sel`.
    unsafe { func(obj, sel, arg) };
}

/// # Safety
/// Must be called on the AppKit main thread with a live `NSWindow` pointer `obj`.
unsafe fn msg_send_set_frame(obj: ObjcId, frame: NSRect, display: bool, animate: bool) {
    let raw: unsafe extern "C" fn() = objc_msgSend;
    // SAFETY: Exact non-variadic `extern "C"` signature for `setFrame:display:animate:`.
    let func = unsafe {
        std::mem::transmute::<
            unsafe extern "C" fn(),
            unsafe extern "C" fn(ObjcId, ObjcSel, NSRect, i8, i8),
        >(raw)
    };
    // SAFETY: Registered AppKit selector on live `NSWindow`.
    unsafe {
        let sel = sel_registerName(c"setFrame:display:animate:".as_ptr());
        func(obj, sel, frame, i8::from(display), i8::from(animate));
    }
}

/// # Safety
/// Must be called on the AppKit main thread with a live `NSArray` receiver `obj`, registered
/// selector `sel`, and `idx < [obj count]`.
unsafe fn msg_send_id_usize(obj: ObjcId, sel: ObjcSel, idx: usize) -> ObjcId {
    let raw: unsafe extern "C" fn() = objc_msgSend;
    // SAFETY: Exact non-variadic `extern "C"` signature for `objectAtIndex:`.
    let func = unsafe {
        std::mem::transmute::<
            unsafe extern "C" fn(),
            unsafe extern "C" fn(ObjcId, ObjcSel, usize) -> ObjcId,
        >(raw)
    };
    // SAFETY: Caller ensures `idx < count` on valid `NSArray`.
    unsafe { func(obj, sel, idx) }
}

pub fn resolve_ns_view_addr(window: &Window) -> Option<usize> {
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return None;
    };
    Some(appkit.ns_view.as_ptr() as usize)
}

/// # Safety
/// Must be called on the AppKit main thread; `ns_view_addr` must be `0` or the address of a live
/// `NSView`.
unsafe fn ns_window_from_view_addr(ns_view_addr: usize) -> ObjcId {
    if ns_view_addr == 0 {
        return std::ptr::null_mut();
    }
    let ns_view = ns_view_addr as ObjcId;
    // SAFETY: `ns_view` is a live `NSView*` on the AppKit main thread.
    unsafe {
        let win_sel = sel_registerName(c"window".as_ptr());
        msg_send_id(ns_view, win_sel)
    }
}

pub fn is_window_hidden_or_minimized(window: &Window) -> bool {
    let Some(addr) = resolve_ns_view_addr(window) else {
        return false;
    };
    // SAFETY: Runs on the AppKit main thread while `window` is borrowed.
    unsafe {
        let ns_window = ns_window_from_view_addr(addr);
        if ns_window.is_null() {
            return false;
        }
        let visible = msg_send_bool(ns_window, sel_registerName(c"isVisible".as_ptr()));
        let mini = msg_send_bool(ns_window, sel_registerName(c"isMiniaturized".as_ptr()));
        !visible || mini
    }
}

/// Returns `true` when focus genuinely moved to another macOS application (`![NSApp isActive]`)
/// rather than to a Pawsh-owned sheet, panel, popover, or IME candidate window.
pub fn is_app_inactive(window: &Window) -> bool {
    if resolve_ns_view_addr(window).is_none() {
        return true;
    }
    // SAFETY: Queries `[NSApplication sharedApplication].isActive` on AppKit main thread.
    unsafe {
        let app_cls = objc_getClass(c"NSApplication".as_ptr());
        if app_cls.is_null() {
            return true;
        }
        let shared_app = msg_send_id(app_cls, sel_registerName(c"sharedApplication".as_ptr()));
        if shared_app.is_null() {
            return true;
        }
        !msg_send_bool(shared_app, sel_registerName(c"isActive".as_ptr()))
    }
}

pub fn set_window_level_deferred(ns_view_addr: usize, enabled: bool) {
    // SAFETY: Runs deferred on the AppKit main thread; `alive` was checked by caller.
    unsafe {
        let ns_window = ns_window_from_view_addr(ns_view_addr);
        if ns_window.is_null() {
            return;
        }
        let level = macos_window_level(enabled);
        msg_send_void_isize(ns_window, sel_registerName(c"setLevel:".as_ptr()), level);
    }
}

/// # Safety
/// Must be called on the AppKit main thread with a live receiver `obj` and registered selectors
/// `sel` and `arg`.
unsafe fn msg_send_bool_sel(obj: ObjcId, sel: ObjcSel, arg: ObjcSel) -> bool {
    let raw: unsafe extern "C" fn() = objc_msgSend;
    // SAFETY: Exact non-variadic `extern "C"` signature for `respondsToSelector:`.
    let func = unsafe {
        std::mem::transmute::<
            unsafe extern "C" fn(),
            unsafe extern "C" fn(ObjcId, ObjcSel, ObjcSel) -> i8,
        >(raw)
    };
    // SAFETY: Caller supplies live `obj` and registered selectors.
    unsafe { func(obj, sel, arg) != 0 }
}

/// # Safety
/// Must be called on the AppKit main thread with a live `NSScreen` pointer `screen`.
unsafe fn screen_localized_name(screen: ObjcId) -> Option<String> {
    // SAFETY: Checks `respondsToSelector:` before calling macOS 10.15+ `localizedName`.
    unsafe {
        let sel = sel_registerName(c"localizedName".as_ptr());
        if !msg_send_bool_sel(
            screen,
            sel_registerName(c"respondsToSelector:".as_ptr()),
            sel,
        ) {
            return None;
        }
        let name_obj = msg_send_id(screen, sel);
        if name_obj.is_null() {
            return None;
        }
        let raw: unsafe extern "C" fn() = objc_msgSend;
        let utf8_fn = std::mem::transmute::<
            unsafe extern "C" fn(),
            unsafe extern "C" fn(ObjcId, ObjcSel) -> *const c_char,
        >(raw);
        let cstr = utf8_fn(name_obj, sel_registerName(c"UTF8String".as_ptr()));
        if cstr.is_null() {
            return None;
        }
        Some(CStr::from_ptr(cstr).to_string_lossy().into_owned())
    }
}

/// # Safety
/// Must be called on the AppKit main thread with a live `NSWindow` pointer `ns_window`.
unsafe fn resolve_target_screen(ns_window: ObjcId, monitor: &QuakeMonitor) -> ObjcId {
    // SAFETY: Queries `[NSScreen screens]` / `[NSEvent mouseLocation]` / `ns_window.screen`
    // on the AppKit main thread with a validated live `NSWindow`.
    unsafe {
        let screen_cls = objc_getClass(c"NSScreen".as_ptr());
        if screen_cls.is_null() {
            return std::ptr::null_mut();
        }
        let screens = msg_send_id(screen_cls, sel_registerName(c"screens".as_ptr()));
        let count = if screens.is_null() {
            0
        } else {
            msg_send_usize(screens, sel_registerName(c"count".as_ptr()))
        };
        let obj_at_idx = sel_registerName(c"objectAtIndex:".as_ptr());
        let primary = if count > 0 {
            msg_send_id_usize(screens, obj_at_idx, 0)
        } else {
            msg_send_id(screen_cls, sel_registerName(c"mainScreen".as_ptr()))
        };
        let fallback = || {
            let win_screen = msg_send_id(ns_window, sel_registerName(c"screen".as_ptr()));
            if win_screen.is_null() {
                primary
            } else {
                win_screen
            }
        };

        match monitor.sanitized() {
            QuakeMonitor::Primary => primary,
            QuakeMonitor::Index(idx) => {
                if idx < count {
                    msg_send_id_usize(screens, obj_at_idx, idx)
                } else {
                    primary
                }
            }
            QuakeMonitor::Active => {
                let event_cls = objc_getClass(c"NSEvent".as_ptr());
                if !event_cls.is_null() && count > 0 {
                    let mouse =
                        msg_send_point(event_cls, sel_registerName(c"mouseLocation".as_ptr()));
                    let frame_sel = sel_registerName(c"frame".as_ptr());
                    for i in 0..count {
                        let scr = msg_send_id_usize(screens, obj_at_idx, i);
                        if scr.is_null() {
                            continue;
                        }
                        let f = msg_send_rect(scr, frame_sel);
                        if mouse.x >= f.origin.x
                            && mouse.x < f.origin.x + f.size.width
                            && mouse.y >= f.origin.y
                            && mouse.y < f.origin.y + f.size.height
                        {
                            return scr;
                        }
                    }
                }
                fallback()
            }
            QuakeMonitor::Named(target) => {
                for i in 0..count {
                    let scr = msg_send_id_usize(screens, obj_at_idx, i);
                    if !scr.is_null()
                        && screen_localized_name(scr)
                            .is_some_and(|n| n.eq_ignore_ascii_case(&target))
                    {
                        return scr;
                    }
                }
                primary
            }
        }
    }
}

pub fn apply_quake_deferred(
    ns_view_addr: usize,
    cfg: &QuakeSettings,
    visible: bool,
    saved_behavior: Option<&Arc<AtomicUsize>>,
) {
    // SAFETY: Runs deferred on GPUI's foreground executor (AppKit main thread, no `App` borrow).
    unsafe {
        let ns_window = ns_window_from_view_addr(ns_view_addr);
        if ns_window.is_null() {
            return;
        }

        if !visible {
            msg_send_void_id(
                ns_window,
                sel_registerName(c"orderOut:".as_ptr()),
                std::ptr::null_mut(),
            );
            // If no other Pawsh windows remain visible, hide the app so macOS immediately
            // returns keyboard focus to whichever application was active underneath.
            let app_cls = objc_getClass(c"NSApplication".as_ptr());
            if !app_cls.is_null() {
                let shared_app =
                    msg_send_id(app_cls, sel_registerName(c"sharedApplication".as_ptr()));
                if !shared_app.is_null() {
                    let windows = msg_send_id(shared_app, sel_registerName(c"windows".as_ptr()));
                    let count = if windows.is_null() {
                        0
                    } else {
                        msg_send_usize(windows, sel_registerName(c"count".as_ptr()))
                    };
                    let obj_at_idx = sel_registerName(c"objectAtIndex:".as_ptr());
                    let is_vis_sel = sel_registerName(c"isVisible".as_ptr());
                    let mut any_other_visible = false;
                    for i in 0..count {
                        let w = msg_send_id_usize(windows, obj_at_idx, i);
                        if !w.is_null() && w != ns_window && msg_send_bool(w, is_vis_sel) {
                            any_other_visible = true;
                            break;
                        }
                    }
                    if !any_other_visible {
                        msg_send_void_id(
                            shared_app,
                            sel_registerName(c"hide:".as_ptr()),
                            std::ptr::null_mut(),
                        );
                    }
                }
            }
            return;
        }

        // Avoid mutating frame/style if user placed window in native macOS fullscreen Space.
        let style_mask = msg_send_usize(ns_window, sel_registerName(c"styleMask".as_ptr()));
        if (style_mask & NS_WINDOW_STYLE_FULL_SCREEN) != 0 {
            msg_send_void_id(
                ns_window,
                sel_registerName(c"makeKeyAndOrderFront:".as_ptr()),
                std::ptr::null_mut(),
            );
            return;
        }

        let cur_behavior =
            msg_send_usize(ns_window, sel_registerName(c"collectionBehavior".as_ptr()));
        if let Some(slot) = saved_behavior {
            let _ = slot.compare_exchange(
                MACOS_COLLECTION_BEHAVIOR_UNSET,
                cur_behavior,
                Ordering::AcqRel,
                Ordering::Acquire,
            );
        }
        // `CanJoinAllSpaces` and `MoveToActiveSpace` are mutually exclusive in AppKit.
        let quake_behavior = (cur_behavior & !NS_COLLECTION_CAN_JOIN_ALL_SPACES)
            | NS_COLLECTION_MOVE_TO_ACTIVE_SPACE
            | NS_COLLECTION_FULL_SCREEN_AUXILIARY;
        msg_send_void_usize(
            ns_window,
            sel_registerName(c"setCollectionBehavior:".as_ptr()),
            quake_behavior,
        );
        msg_send_void_isize(
            ns_window,
            sel_registerName(c"setLevel:".as_ptr()),
            MACOS_FLOATING_WINDOW_LEVEL,
        );
        msg_send_void_size(
            ns_window,
            sel_registerName(c"setContentMinSize:".as_ptr()),
            NSSize {
                width: f64::from(QUAKE_MIN_LOGICAL_WIDTH),
                height: f64::from(QUAKE_MIN_LOGICAL_HEIGHT),
            },
        );

        if msg_send_bool(ns_window, sel_registerName(c"isMiniaturized".as_ptr())) {
            msg_send_void_id(
                ns_window,
                sel_registerName(c"deminiaturize:".as_ptr()),
                std::ptr::null_mut(),
            );
        }

        let screen = resolve_target_screen(ns_window, &cfg.monitor);
        if !screen.is_null() {
            let vf = msg_send_rect(screen, sel_registerName(c"visibleFrame".as_ptr()));
            let (x, y, w, h) = compute_macos_quake_nsrect(
                vf.origin.x,
                vf.origin.y,
                vf.size.width,
                vf.size.height,
                cfg,
            );
            msg_send_set_frame(
                ns_window,
                NSRect {
                    origin: NSPoint { x, y },
                    size: NSSize {
                        width: w,
                        height: h,
                    },
                },
                true,
                false,
            );
        }

        let was_visible = msg_send_bool(ns_window, sel_registerName(c"isVisible".as_ptr()));
        if !was_visible {
            let ns_view = ns_view_addr as ObjcId;
            msg_send_void_bool(
                ns_view,
                sel_registerName(c"setNeedsDisplay:".as_ptr()),
                true,
            );
        }
        let app_cls = objc_getClass(c"NSApplication".as_ptr());
        if !app_cls.is_null() {
            let shared_app = msg_send_id(app_cls, sel_registerName(c"sharedApplication".as_ptr()));
            if !shared_app.is_null() {
                msg_send_void_bool(
                    shared_app,
                    sel_registerName(c"activateIgnoringOtherApps:".as_ptr()),
                    true,
                );
            }
        }
        msg_send_void_id(
            ns_window,
            sel_registerName(c"makeKeyAndOrderFront:".as_ptr()),
            std::ptr::null_mut(),
        );
    }
}

pub fn restore_normal_deferred(
    ns_view_addr: usize,
    saved_bounds: Option<&WindowBoundsState>,
    saved_behavior: Option<&Arc<AtomicUsize>>,
    always_on_top: bool,
) {
    // SAFETY: Runs deferred on GPUI's foreground executor (AppKit main thread, no `App` borrow).
    unsafe {
        let ns_window = ns_window_from_view_addr(ns_view_addr);
        if ns_window.is_null() {
            return;
        }

        if let Some(slot) = saved_behavior {
            let orig = slot.swap(MACOS_COLLECTION_BEHAVIOR_UNSET, Ordering::AcqRel);
            if orig != MACOS_COLLECTION_BEHAVIOR_UNSET {
                msg_send_void_usize(
                    ns_window,
                    sel_registerName(c"setCollectionBehavior:".as_ptr()),
                    orig,
                );
            }
        }
        msg_send_void_isize(
            ns_window,
            sel_registerName(c"setLevel:".as_ptr()),
            macos_window_level(always_on_top),
        );
        msg_send_void_size(
            ns_window,
            sel_registerName(c"setContentMinSize:".as_ptr()),
            NSSize {
                width: f64::from(MIN_WINDOW_WIDTH),
                height: f64::from(MIN_WINDOW_HEIGHT),
            },
        );

        let screen = resolve_target_screen(ns_window, &QuakeMonitor::Primary);
        if !screen.is_null() {
            let sf = msg_send_rect(screen, sel_registerName(c"frame".as_ptr()));
            let vf = msg_send_rect(screen, sel_registerName(c"visibleFrame".as_ptr()));
            let frame = if let Some(b) = saved_bounds {
                let w = f64::from(b.width.max(MIN_WINDOW_WIDTH)).min(vf.size.width);
                let h = f64::from(b.height.max(MIN_WINDOW_HEIGHT)).min(vf.size.height);
                // Convert GPUI top-left display-relative origin back to AppKit bottom-left.
                let raw_x = sf.origin.x + f64::from(b.x);
                let raw_y = sf.origin.y + sf.size.height - f64::from(b.y) - h;
                let x = raw_x.clamp(
                    vf.origin.x,
                    (vf.origin.x + vf.size.width - w).max(vf.origin.x),
                );
                let y = raw_y.clamp(
                    vf.origin.y,
                    (vf.origin.y + vf.size.height - h).max(vf.origin.y),
                );
                NSRect {
                    origin: NSPoint { x, y },
                    size: NSSize {
                        width: w,
                        height: h,
                    },
                }
            } else {
                let w = 1240.0_f64.min(vf.size.width);
                let h = 780.0_f64.min(vf.size.height);
                NSRect {
                    origin: NSPoint {
                        x: vf.origin.x + (vf.size.width - w) * 0.5,
                        y: vf.origin.y + (vf.size.height - h) * 0.5,
                    },
                    size: NSSize {
                        width: w,
                        height: h,
                    },
                }
            };
            msg_send_set_frame(ns_window, frame, true, false);
        }

        msg_send_void_id(
            ns_window,
            sel_registerName(c"makeKeyAndOrderFront:".as_ptr()),
            std::ptr::null_mut(),
        );
    }
}
