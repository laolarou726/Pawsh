//! Pure-Rust Windows accessibility bridge using Win32 `user32.dll` (`NotifyWinEvent`) and
//! dynamic `LoadLibraryW`/`GetProcAddress` probing of `uiautomationcore.dll`
//! (`UiaClientsAreListening`, `UiaHostProviderFromHwnd`, `UiaRaiseNotificationEvent`).
//!
//! When no UI Automation client (NVDA, JAWS, Narrator, etc.) is listening, all event hooks
//! short-circuit immediately with zero heap allocation and zero FFI announcement overhead.

use crate::a11y::platform::protocol::{
    UIA_NOTIFICATION_KIND_OTHER, UIA_TEXT_CHANGED_EVENT_ID, UIA_TEXT_SELECTION_CHANGED_EVENT_ID,
    WIN_CHILDID_SELF, WIN_EVENT_OBJECT_FOCUS, WIN_EVENT_OBJECT_LIVEREGIONCHANGED,
    WIN_EVENT_OBJECT_NAMECHANGE, WIN_EVENT_OBJECT_REORDER, WIN_EVENT_OBJECT_TEXTSELECTIONCHANGED,
    WIN_EVENT_OBJECT_VALUECHANGE, WIN_EVENT_SYSTEM_FOREGROUND, WIN_OBJID_CLIENT,
    uia_notification_processing, win_child_id_for_node,
};
use crate::a11y::platform::{NativeWindowHandle, PlatformA11yBackend, PlatformA11yBridge};
use crate::a11y::terminal_adapter::A11yAnnouncement;
use crate::a11y::tree::{A11yLivePoliteness, A11yNode, A11yNodeId, A11yTreeUpdate};
use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicIsize, Ordering};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::core::{s, w};

#[link(name = "user32")]
unsafe extern "system" {
    fn NotifyWinEvent(event: u32, hwnd: isize, id_object: i32, id_child: i32);
    fn IsWindow(hwnd: isize) -> i32;
}

#[link(name = "oleaut32")]
unsafe extern "system" {
    fn SysAllocString(psz: *const u16) -> *mut u16;
    fn SysFreeString(bstr: *mut u16);
}

type UiaClientsAreListeningFn = unsafe extern "system" fn() -> i32;
type UiaHostProviderFromHwndFn = unsafe extern "system" fn(isize, *mut *mut c_void) -> i32;
type UiaRaiseNotificationEventFn =
    unsafe extern "system" fn(*mut c_void, i32, i32, *mut u16, *mut u16) -> i32;
type UiaRaiseAutomationEventFn = unsafe extern "system" fn(*mut c_void, i32) -> i32;

struct UiaDynamicApi {
    clients_are_listening: Option<UiaClientsAreListeningFn>,
    host_provider_from_hwnd: Option<UiaHostProviderFromHwndFn>,
    raise_notification_event: Option<UiaRaiseNotificationEventFn>,
    raise_automation_event: Option<UiaRaiseAutomationEventFn>,
}

impl UiaDynamicApi {
    fn load() -> &'static Self {
        static API: OnceLock<UiaDynamicApi> = OnceLock::new();
        API.get_or_init(|| {
            // SAFETY: Loading the standard Windows system DLL once for process lifetime.
            let Ok(module) = (unsafe { LoadLibraryW(w!("uiautomationcore.dll")) }) else {
                tracing::debug!("uiautomationcore.dll unavailable; Windows UIA bridge inactive");
                return Self {
                    clients_are_listening: None,
                    host_provider_from_hwnd: None,
                    raise_notification_event: None,
                    raise_automation_event: None,
                };
            };

            // SAFETY: Symbol names are static NUL-terminated ASCII strings matching Windows
            // `UIAutomationCoreApi.h` `extern "system"` function signatures.
            unsafe {
                type RawFarProc = unsafe extern "system" fn() -> isize;
                let clients_are_listening = GetProcAddress(module, s!("UiaClientsAreListening"))
                    .map(|f| std::mem::transmute::<RawFarProc, UiaClientsAreListeningFn>(f));
                let host_provider_from_hwnd = GetProcAddress(module, s!("UiaHostProviderFromHwnd"))
                    .map(|f| std::mem::transmute::<RawFarProc, UiaHostProviderFromHwndFn>(f));
                let raise_notification_event =
                    GetProcAddress(module, s!("UiaRaiseNotificationEvent"))
                        .map(|f| std::mem::transmute::<RawFarProc, UiaRaiseNotificationEventFn>(f));
                let raise_automation_event = GetProcAddress(module, s!("UiaRaiseAutomationEvent"))
                    .map(|f| std::mem::transmute::<RawFarProc, UiaRaiseAutomationEventFn>(f));

                Self {
                    clients_are_listening,
                    host_provider_from_hwnd,
                    raise_notification_event,
                    raise_automation_event,
                }
            }
        })
    }

    #[inline]
    fn clients_are_listening(&self) -> bool {
        let Some(f) = self.clients_are_listening else {
            return false;
        };
        // SAFETY: `UiaClientsAreListening` takes no arguments and returns a Win32 `BOOL`.
        unsafe { f() != 0 }
    }
}

/// RAII wrapper around a Win32 OLE `BSTR` allocated via `SysAllocString`.
struct BstrGuard(*mut u16);

impl BstrGuard {
    fn from_str(text: &str) -> Option<Self> {
        let mut wide: Vec<u16> = text
            .encode_utf16()
            .map(|cu| if cu == 0 { u16::from(b' ') } else { cu })
            .collect();
        wide.push(0);
        // SAFETY: `wide` is a valid NUL-terminated UTF-16 buffer with no interior NULs.
        let ptr = unsafe { SysAllocString(wide.as_ptr()) };
        if ptr.is_null() { None } else { Some(Self(ptr)) }
    }

    #[inline]
    const fn as_ptr(&self) -> *mut u16 {
        self.0
    }
}

impl Drop for BstrGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` was allocated by `SysAllocString` and is uniquely owned.
            unsafe {
                SysFreeString(self.0);
            }
        }
    }
}

/// RAII guard releasing an `IRawElementProviderSimple*` COM interface via `IUnknown::Release`.
struct ComProviderGuard(*mut c_void);

impl Drop for ComProviderGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` is a valid COM interface pointer returned by
            // `UiaHostProviderFromHwnd`; vtable slot 2 is `IUnknown::Release`.
            unsafe {
                let vtable = *(self.0.cast::<*const *const c_void>());
                if !vtable.is_null() {
                    let release_fn = std::mem::transmute::<
                        *const c_void,
                        unsafe extern "system" fn(*mut c_void) -> u32,
                    >(*vtable.add(2));
                    let _ = release_fn(self.0);
                }
            }
        }
    }
}

/// Windows native accessibility bridge backed by `NotifyWinEvent` and `uiautomationcore.dll`.
#[derive(Debug, Default)]
pub struct WindowsA11yBridge {
    hwnd: AtomicIsize,
}

impl WindowsA11yBridge {
    #[must_use]
    pub fn new() -> Self {
        Self {
            hwnd: AtomicIsize::new(0),
        }
    }

    fn live_hwnd(&self) -> Option<isize> {
        let raw = self.hwnd.load(Ordering::Acquire);
        if raw == 0 {
            return None;
        }
        // SAFETY: `IsWindow` safely validates any candidate `HWND` without dereferencing Rust memory.
        if unsafe { IsWindow(raw) != 0 } {
            Some(raw)
        } else {
            None
        }
    }

    fn emit_win_event(&self, event: u32, node_id: A11yNodeId) {
        if !self.is_active() {
            return;
        }
        let Some(hwnd) = self.live_hwnd() else {
            return;
        };
        let child_id = win_child_id_for_node(node_id);
        // SAFETY: `hwnd` was verified via `IsWindow`; `NotifyWinEvent` accepts scalar arguments.
        unsafe {
            NotifyWinEvent(event, hwnd, WIN_OBJID_CLIENT, child_id);
        }
    }

    fn raise_uia_notification(hwnd: isize, announcement: &A11yAnnouncement) -> bool {
        let api = UiaDynamicApi::load();
        let (Some(get_host), Some(raise_fn)) =
            (api.host_provider_from_hwnd, api.raise_notification_event)
        else {
            return false;
        };

        let mut raw_provider: *mut c_void = std::ptr::null_mut();
        // SAFETY: `hwnd` is live and `raw_provider` is a valid stack out-pointer.
        let hr = unsafe { get_host(hwnd, &raw mut raw_provider) };
        if hr < 0 || raw_provider.is_null() {
            return false;
        }
        let provider = ComProviderGuard(raw_provider);

        let Some(msg_bstr) = BstrGuard::from_str(&announcement.message) else {
            return false;
        };
        let Some(activity_bstr) = BstrGuard::from_str("pawsh.a11y.live") else {
            return false;
        };
        let processing = uia_notification_processing(announcement.politeness);

        // SAFETY: `provider.0` is a live `IRawElementProviderSimple*` and both BSTR handles remain
        // valid for the duration of the synchronous FFI call.
        let raise_hr = unsafe {
            raise_fn(
                provider.0,
                UIA_NOTIFICATION_KIND_OTHER,
                processing,
                msg_bstr.as_ptr(),
                activity_bstr.as_ptr(),
            )
        };
        raise_hr >= 0
    }

    fn raise_uia_automation_event(hwnd: isize, event_id: i32) -> bool {
        let api = UiaDynamicApi::load();
        let (Some(get_host), Some(raise_fn)) =
            (api.host_provider_from_hwnd, api.raise_automation_event)
        else {
            return false;
        };
        let mut raw_provider: *mut c_void = std::ptr::null_mut();
        // SAFETY: `hwnd` is live and `raw_provider` is a valid stack out-pointer.
        let hr = unsafe { get_host(hwnd, &raw mut raw_provider) };
        if hr < 0 || raw_provider.is_null() {
            return false;
        }
        let provider = ComProviderGuard(raw_provider);
        // SAFETY: `provider.0` is a live `IRawElementProviderSimple*` and `event_id` is a UIA constant.
        unsafe { raise_fn(provider.0, event_id) >= 0 }
    }
}

impl PlatformA11yBridge for WindowsA11yBridge {
    fn backend(&self) -> PlatformA11yBackend {
        PlatformA11yBackend::WindowsUiaWinEvent
    }

    fn is_active(&self) -> bool {
        UiaDynamicApi::load().clients_are_listening()
    }

    fn attach_window(&self, handle: NativeWindowHandle) {
        if let NativeWindowHandle::Win32(hwnd) = handle {
            self.hwnd.store(hwnd, Ordering::Release);
        } else {
            self.hwnd.store(0, Ordering::Release);
        }
    }

    fn push_tree_update(&self, update: &A11yTreeUpdate) {
        if !self.is_active() || update.is_empty() {
            return;
        }
        if !update.added.is_empty() || !update.removed.is_empty() {
            self.emit_win_event(WIN_EVENT_OBJECT_REORDER, A11yNodeId::ROOT);
        }
        if update.focus_changed
            && let Some(focus_id) = update.focus
        {
            self.emit_win_event(WIN_EVENT_OBJECT_FOCUS, focus_id);
        }
    }

    fn notify_focus_changed(&self, node: &A11yNode) {
        self.emit_win_event(WIN_EVENT_OBJECT_FOCUS, node.id);
    }

    fn notify_value_changed(&self, node_id: A11yNodeId, _value: &str) {
        self.emit_win_event(WIN_EVENT_OBJECT_VALUECHANGE, node_id);
    }

    fn notify_name_changed(&self, node_id: A11yNodeId, _name: &str) {
        self.emit_win_event(WIN_EVENT_OBJECT_NAMECHANGE, node_id);
    }

    fn notify_text_selection_changed(
        &self,
        node_id: A11yNodeId,
        _start_utf16: usize,
        _end_utf16: usize,
    ) {
        if self.is_active()
            && let Some(hwnd) = self.live_hwnd()
            && Self::raise_uia_automation_event(hwnd, UIA_TEXT_SELECTION_CHANGED_EVENT_ID)
        {
            return;
        }
        self.emit_win_event(WIN_EVENT_OBJECT_TEXTSELECTIONCHANGED, node_id);
    }

    fn notify_caret_moved(&self, node_id: A11yNodeId, _char_offset: usize) {
        self.notify_text_selection_changed(node_id, 0, 0);
    }

    fn notify_text_inserted(&self, node_id: A11yNodeId, _offset: usize, text: &str) {
        if text.is_empty() || !self.is_active() {
            return;
        }
        if let Some(hwnd) = self.live_hwnd()
            && Self::raise_uia_automation_event(hwnd, UIA_TEXT_CHANGED_EVENT_ID)
        {
            return;
        }
        self.emit_win_event(WIN_EVENT_OBJECT_VALUECHANGE, node_id);
    }

    fn notify_window_activated(&self, _title: &str) {
        self.emit_win_event(WIN_EVENT_SYSTEM_FOREGROUND, A11yNodeId::ROOT);
    }

    fn announce(&self, announcement: &A11yAnnouncement) {
        if announcement.politeness == A11yLivePoliteness::Off || !self.is_active() {
            return;
        }
        let Some(hwnd) = self.live_hwnd() else {
            return;
        };
        if !Self::raise_uia_notification(hwnd, announcement) {
            // Fallback for older Windows builds without `UiaRaiseNotificationEvent`.
            // SAFETY: `hwnd` was validated by `live_hwnd()`.
            unsafe {
                NotifyWinEvent(
                    WIN_EVENT_OBJECT_LIVEREGIONCHANGED,
                    hwnd,
                    WIN_OBJID_CLIENT,
                    WIN_CHILDID_SELF,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_bridge_probes_uia_cleanly_and_handles_bstr_roundtrip() {
        let api = UiaDynamicApi::load();
        assert!(
            api.clients_are_listening.is_some(),
            "uiautomationcore.dll should expose UiaClientsAreListening on Windows"
        );

        let bstr = BstrGuard::from_str("Pawsh 终端").expect("SysAllocString should succeed");
        assert!(!bstr.as_ptr().is_null());

        let bridge = WindowsA11yBridge::new();
        assert_eq!(bridge.backend(), PlatformA11yBackend::WindowsUiaWinEvent);
        // Unattached window is always safe and non-panicking.
        bridge.attach_window(NativeWindowHandle::None);
        bridge.announce(&A11yAnnouncement {
            message: "test".to_string(),
            politeness: A11yLivePoliteness::Polite,
            timestamp_ms: 0,
        });
    }
}
