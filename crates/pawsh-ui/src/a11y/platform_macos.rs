//! Pure-Rust macOS accessibility bridge using Objective-C runtime & AppKit FFI
//! (`NSAccessibilityPostNotificationWithUserInfo` / `NSAccessibilityPostNotification`)
//! to deliver focus, value, selection, and prioritized VoiceOver announcements.

use crate::a11y::platform::protocol::{
    MACOS_ANNOUNCEMENT_KEY, MACOS_ANNOUNCEMENT_REQUESTED, MACOS_FOCUSED_UI_ELEMENT_CHANGED,
    MACOS_LAYOUT_CHANGED, MACOS_MAIN_WINDOW_CHANGED, MACOS_PRIORITY_KEY,
    MACOS_SELECTED_TEXT_CHANGED, MACOS_TITLE_CHANGED, MACOS_VALUE_CHANGED,
    macos_announcement_priority,
};
use crate::a11y::platform::{NativeWindowHandle, PlatformA11yBackend, PlatformA11yBridge};
use crate::a11y::terminal_adapter::A11yAnnouncement;
use crate::a11y::tree::{A11yLivePoliteness, A11yNode, A11yNodeId, A11yRole, A11yTreeUpdate};
use parking_lot::Mutex;
use std::ffi::{CString, c_char, c_void};
use std::sync::atomic::{AtomicUsize, Ordering};

type ObjcId = *mut c_void;
type ObjcSel = *mut c_void;

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> ObjcId;
    fn sel_registerName(name: *const c_char) -> ObjcSel;
    fn objc_msgSend();
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(pool: *mut c_void);
}

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    fn NSAccessibilityPostNotification(element: ObjcId, notification: ObjcId);
    fn NSAccessibilityPostNotificationWithUserInfo(
        element: ObjcId,
        notification: ObjcId,
        user_info: ObjcId,
    );
}

/// RAII Objective-C autorelease pool guard preventing temporary Foundation object leaks.
struct AutoreleasePool(*mut c_void);

impl AutoreleasePool {
    fn push() -> Self {
        // SAFETY: Always paired with `objc_autoreleasePoolPop` in `Drop`.
        Self(unsafe { objc_autoreleasePoolPush() })
    }
}

impl Drop for AutoreleasePool {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: Pops the matching autorelease pool pushed on the same thread.
            unsafe {
                objc_autoreleasePoolPop(self.0);
            }
        }
    }
}

/// # Safety
/// Must be called on the AppKit main thread with a live receiver `target` and a registered
/// selector `sel` returning `id`.
unsafe fn msg_send_0_id(target: ObjcId, sel: ObjcSel) -> ObjcId {
    let raw_send: unsafe extern "C" fn() = objc_msgSend;
    // SAFETY: Caller guarantees `target` and `sel` match an Objective-C method returning `id`.
    unsafe {
        let f = std::mem::transmute::<
            unsafe extern "C" fn(),
            unsafe extern "C" fn(ObjcId, ObjcSel) -> ObjcId,
        >(raw_send);
        f(target, sel)
    }
}

/// # Safety
/// Must be called on the AppKit main thread with a live receiver `target` and a registered
/// selector `sel` returning `BOOL`.
unsafe fn msg_send_0_bool(target: ObjcId, sel: ObjcSel) -> bool {
    let raw_send: unsafe extern "C" fn() = objc_msgSend;
    // SAFETY: Caller guarantees `target` and `sel` match an Objective-C method returning `BOOL`.
    unsafe {
        let f = std::mem::transmute::<
            unsafe extern "C" fn(),
            unsafe extern "C" fn(ObjcId, ObjcSel) -> i8,
        >(raw_send);
        f(target, sel) != 0
    }
}

/// # Safety
/// Must be called on the AppKit main thread with a live receiver `target`, a registered selector
/// `sel` taking `const char *` and returning `id`, and a valid NUL-terminated C string `arg`.
unsafe fn msg_send_1_ptr(target: ObjcId, sel: ObjcSel, arg: *const c_char) -> ObjcId {
    let raw_send: unsafe extern "C" fn() = objc_msgSend;
    // SAFETY: Caller guarantees `target` and `sel` match a single `const char *` method returning `id`.
    unsafe {
        let f = std::mem::transmute::<
            unsafe extern "C" fn(),
            unsafe extern "C" fn(ObjcId, ObjcSel, *const c_char) -> ObjcId,
        >(raw_send);
        f(target, sel, arg)
    }
}

/// # Safety
/// Must be called on the AppKit main thread with a live receiver `target` and a registered
/// selector `sel` taking `NSInteger` and returning `id`.
unsafe fn msg_send_1_isize(target: ObjcId, sel: ObjcSel, arg: isize) -> ObjcId {
    let raw_send: unsafe extern "C" fn() = objc_msgSend;
    // SAFETY: Caller guarantees `target` and `sel` match a single `NSInteger` method returning `id`.
    unsafe {
        let f = std::mem::transmute::<
            unsafe extern "C" fn(),
            unsafe extern "C" fn(ObjcId, ObjcSel, isize) -> ObjcId,
        >(raw_send);
        f(target, sel, arg)
    }
}

/// # Safety
/// Must be called on the AppKit main thread with class `cls`, selector `sel`, and `objects`/`keys`
/// each pointing to `count` valid Objective-C object pointers.
unsafe fn msg_send_dict_for_keys(
    cls: ObjcId,
    sel: ObjcSel,
    objects: *const ObjcId,
    keys: *const ObjcId,
    count: usize,
) -> ObjcId {
    let raw_send: unsafe extern "C" fn() = objc_msgSend;
    // SAFETY: Caller guarantees `objects` and `keys` hold `count` valid Objective-C object pointers.
    unsafe {
        let f = std::mem::transmute::<
            unsafe extern "C" fn(),
            unsafe extern "C" fn(ObjcId, ObjcSel, *const ObjcId, *const ObjcId, usize) -> ObjcId,
        >(raw_send);
        f(cls, sel, objects, keys, count)
    }
}

/// # Safety
/// Must be called on the AppKit main thread within an active autorelease pool.
unsafe fn ns_string(text: &str) -> ObjcId {
    let Ok(cstr) = CString::new(text.replace('\0', " ")) else {
        return std::ptr::null_mut();
    };
    // SAFETY: `NSString` and `stringWithUTF8String:` are standard Foundation symbols.
    unsafe {
        let cls = objc_getClass(c"NSString".as_ptr());
        if cls.is_null() {
            return std::ptr::null_mut();
        }
        let sel = sel_registerName(c"stringWithUTF8String:".as_ptr());
        msg_send_1_ptr(cls, sel, cstr.as_ptr())
    }
}

/// # Safety
/// Must be called on the AppKit main thread within an active autorelease pool.
unsafe fn ns_number_isize(val: isize) -> ObjcId {
    // SAFETY: `NSNumber` and `numberWithInteger:` are standard Foundation symbols.
    unsafe {
        let cls = objc_getClass(c"NSNumber".as_ptr());
        if cls.is_null() {
            return std::ptr::null_mut();
        }
        let sel = sel_registerName(c"numberWithInteger:".as_ptr());
        msg_send_1_isize(cls, sel, val)
    }
}

/// # Safety
/// Must be called on the AppKit main thread.
unsafe fn voiceover_is_enabled() -> bool {
    let _pool = AutoreleasePool::push();
    // SAFETY: Queries `[[NSWorkspace sharedWorkspace] isVoiceOverEnabled]` (macOS 10.13+).
    unsafe {
        let cls = objc_getClass(c"NSWorkspace".as_ptr());
        if cls.is_null() {
            return false;
        }
        let shared_sel = sel_registerName(c"sharedWorkspace".as_ptr());
        let workspace = msg_send_0_id(cls, shared_sel);
        if workspace.is_null() {
            return false;
        }
        let vo_sel = sel_registerName(c"isVoiceOverEnabled".as_ptr());
        let responds_sel = sel_registerName(c"respondsToSelector:".as_ptr());
        let raw_send: unsafe extern "C" fn() = objc_msgSend;
        let responds_fn = std::mem::transmute::<
            unsafe extern "C" fn(),
            unsafe extern "C" fn(ObjcId, ObjcSel, ObjcSel) -> i8,
        >(raw_send);
        if responds_fn(workspace, responds_sel, vo_sel) == 0 {
            return false;
        }
        msg_send_0_bool(workspace, vo_sel)
    }
}

#[derive(Debug, Default)]
struct MacOsBridgeSnapshot {
    focused_node: Option<(A11yNodeId, A11yRole, String)>,
    last_caret_offset: Option<(A11yNodeId, usize)>,
    last_selection_utf16: Option<(A11yNodeId, usize, usize)>,
}

/// macOS AppKit / VoiceOver accessibility bridge.
#[derive(Debug, Default)]
pub struct MacOsA11yBridge {
    ns_view: AtomicUsize,
    snapshot: Mutex<MacOsBridgeSnapshot>,
}

impl MacOsA11yBridge {
    #[must_use]
    pub fn new() -> Self {
        Self {
            ns_view: AtomicUsize::new(0),
            snapshot: Mutex::new(MacOsBridgeSnapshot::default()),
        }
    }

    /// Returns the most recently focused node mirrored through this bridge, if any.
    #[must_use]
    pub fn focused_node(&self) -> Option<(A11yNodeId, A11yRole, String)> {
        self.snapshot.lock().focused_node.clone()
    }

    /// Returns the most recent `(node_id, char_offset)` caret update observed by this bridge.
    #[must_use]
    pub fn last_caret_offset(&self) -> Option<(A11yNodeId, usize)> {
        self.snapshot.lock().last_caret_offset
    }

    /// Returns the most recent `(node_id, start_utf16, end_utf16)` selection update observed.
    #[must_use]
    pub fn last_selection_utf16(&self) -> Option<(A11yNodeId, usize, usize)> {
        self.snapshot.lock().last_selection_utf16
    }

    /// # Safety
    /// Must be called on the AppKit main thread while any attached `NSView` handle remains alive.
    unsafe fn target_element(&self) -> ObjcId {
        let raw = self.ns_view.load(Ordering::Acquire);
        if raw != 0 {
            let view = raw as ObjcId;
            // Prefer the owning `NSWindow` when available so VoiceOver reliably delivers
            // `AXAnnouncementRequested` notifications.
            // SAFETY: `view` is a live `NSView*` attached via `NativeWindowHandle::AppKit`,
            // and `window` is a standard `NSView` selector returning `NSWindow*` (or nil).
            let win = unsafe {
                let win_sel = sel_registerName(c"window".as_ptr());
                msg_send_0_id(view, win_sel)
            };
            return if win.is_null() { view } else { win };
        }
        // Fallback to `[NSApplication sharedApplication]` when no specific NSView is attached.
        // SAFETY: Standard AppKit singleton lookup.
        unsafe {
            let cls = objc_getClass(c"NSApplication".as_ptr());
            if cls.is_null() {
                return std::ptr::null_mut();
            }
            let sel = sel_registerName(c"sharedApplication".as_ptr());
            msg_send_0_id(cls, sel)
        }
    }

    fn post_simple(&self, notification_name: &str) {
        if !self.is_active() {
            return;
        }
        let _pool = AutoreleasePool::push();
        // SAFETY: All Objective-C objects are created inside `AutoreleasePool` and validated non-null.
        unsafe {
            let element = self.target_element();
            let notif = ns_string(notification_name);
            if !element.is_null() && !notif.is_null() {
                NSAccessibilityPostNotification(element, notif);
            }
        }
    }
}

impl PlatformA11yBridge for MacOsA11yBridge {
    fn backend(&self) -> PlatformA11yBackend {
        PlatformA11yBackend::MacOsNsAccessibility
    }

    fn is_active(&self) -> bool {
        // SAFETY: Safe query against `NSWorkspace.sharedWorkspace.isVoiceOverEnabled`.
        unsafe { voiceover_is_enabled() }
    }

    fn attach_window(&self, handle: NativeWindowHandle) {
        if let NativeWindowHandle::AppKit(ptr) = handle {
            self.ns_view.store(ptr, Ordering::Release);
        } else {
            self.ns_view.store(0, Ordering::Release);
        }
    }

    fn push_tree_update(&self, update: &A11yTreeUpdate) {
        if !self.is_active() || update.is_empty() {
            return;
        }
        if !update.added.is_empty() || !update.removed.is_empty() {
            self.post_simple(MACOS_LAYOUT_CHANGED);
        }
        if update.focus_changed {
            self.post_simple(MACOS_FOCUSED_UI_ELEMENT_CHANGED);
        }
    }

    fn notify_focus_changed(&self, node: &A11yNode) {
        self.snapshot.lock().focused_node = Some((node.id, node.role, node.label.clone()));
        self.post_simple(MACOS_FOCUSED_UI_ELEMENT_CHANGED);
    }

    fn notify_value_changed(&self, _node_id: A11yNodeId, _value: &str) {
        self.post_simple(MACOS_VALUE_CHANGED);
    }

    fn notify_name_changed(&self, _node_id: A11yNodeId, _name: &str) {
        self.post_simple(MACOS_TITLE_CHANGED);
    }

    fn notify_text_selection_changed(
        &self,
        node_id: A11yNodeId,
        start_utf16: usize,
        end_utf16: usize,
    ) {
        self.snapshot.lock().last_selection_utf16 = Some((node_id, start_utf16, end_utf16));
        self.post_simple(MACOS_SELECTED_TEXT_CHANGED);
    }

    fn notify_caret_moved(&self, node_id: A11yNodeId, char_offset: usize) {
        self.snapshot.lock().last_caret_offset = Some((node_id, char_offset));
        self.post_simple(MACOS_SELECTED_TEXT_CHANGED);
    }

    fn notify_text_inserted(&self, _node_id: A11yNodeId, _offset: usize, text: &str) {
        if text.is_empty() {
            return;
        }
        self.post_simple(MACOS_VALUE_CHANGED);
    }

    fn notify_window_activated(&self, _title: &str) {
        self.post_simple(MACOS_MAIN_WINDOW_CHANGED);
    }

    fn announce(&self, announcement: &A11yAnnouncement) {
        if announcement.politeness == A11yLivePoliteness::Off || !self.is_active() {
            return;
        }
        let _pool = AutoreleasePool::push();
        // SAFETY: Builds autoreleased `NSString`, `NSNumber`, and `NSDictionary` and posts
        // `NSAccessibilityAnnouncementRequestedNotification` with priority metadata to VoiceOver.
        unsafe {
            let element = self.target_element();
            if element.is_null() {
                return;
            }
            let notif = ns_string(MACOS_ANNOUNCEMENT_REQUESTED);
            let key_msg = ns_string(MACOS_ANNOUNCEMENT_KEY);
            let key_pri = ns_string(MACOS_PRIORITY_KEY);
            let val_msg = ns_string(&announcement.message);
            let val_pri = ns_number_isize(
                isize::try_from(macos_announcement_priority(announcement.politeness)).unwrap_or(0),
            );
            let dict_cls = objc_getClass(c"NSDictionary".as_ptr());

            if notif.is_null()
                || key_msg.is_null()
                || key_pri.is_null()
                || val_msg.is_null()
                || val_pri.is_null()
                || dict_cls.is_null()
            {
                return;
            }

            let objects = [val_msg, val_pri];
            let keys = [key_msg, key_pri];
            let sel = sel_registerName(c"dictionaryWithObjects:forKeys:count:".as_ptr());
            let user_info =
                msg_send_dict_for_keys(dict_cls, sel, objects.as_ptr(), keys.as_ptr(), 2);
            if !user_info.is_null() {
                NSAccessibilityPostNotificationWithUserInfo(element, notif, user_info);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_bridge_tracks_focus_caret_selection_and_is_safe_without_window() {
        let bridge = MacOsA11yBridge::new();
        assert_eq!(bridge.backend(), PlatformA11yBackend::MacOsNsAccessibility);
        bridge.attach_window(NativeWindowHandle::None);

        let term = A11yNode::new(A11yNodeId(42), A11yRole::Terminal, "local — zsh");
        bridge.notify_focus_changed(&term);
        assert_eq!(
            bridge.focused_node(),
            Some((
                A11yNodeId(42),
                A11yRole::Terminal,
                "local — zsh".to_string()
            ))
        );

        bridge.notify_caret_moved(A11yNodeId(42), 18);
        assert_eq!(bridge.last_caret_offset(), Some((A11yNodeId(42), 18)));

        bridge.notify_text_selection_changed(A11yNodeId(42), 4, 18);
        assert_eq!(bridge.last_selection_utf16(), Some((A11yNodeId(42), 4, 18)));

        bridge.notify_name_changed(A11yNodeId::ROOT, "Pawsh — zsh");
        bridge.notify_text_inserted(A11yNodeId(42), 18, "ok\n");
        bridge.notify_window_activated("Pawsh — zsh");
        bridge.announce(&A11yAnnouncement {
            message: "Command succeeded".to_string(),
            politeness: A11yLivePoliteness::Polite,
            timestamp_ms: 100,
        });
    }
}
