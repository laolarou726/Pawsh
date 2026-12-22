//! Cross-platform OS sleep/hibernation wake & network interface change monitor.
//!
//! - **Windows**: `PowerRegisterSuspendResumeNotification` (`Win32_System_Power`) +
//!   `NotifyIpInterfaceChange` (`Win32_NetworkManagement_IpHelper`).
//! - **macOS**: Lightweight FFI to `IOKit` (`IORegisterForSystemPower`) + `SystemConfiguration`
//!   (`SCDynamicStoreCreate` watching `State:/Network/Global/IPv4`) + monotonic-vs-wall fallback.
//! - **Linux**: Raw `AF_NETLINK` (`NETLINK_ROUTE`) multicast socket + monotonic-vs-wall fallback.
//! - **Universal fallback**: Periodic wall-clock vs monotonic-clock drift detector (catches
//!   hibernation/VM pause on every OS even when native callbacks are restricted).
//!
//! The global monitor is started lazily on first subscription so disabled SSH uses zero threads.

use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime};
use tokio::sync::broadcast;

/// Minimum interval between consecutive emitted events of the same kind (300ms debounce).
const DEBOUNCE_WINDOW: Duration = Duration::from_millis(300);

/// Wall-clock jump threshold relative to monotonic elapsed time treated as OS suspend/wake.
const SLEEP_JUMP_THRESHOLD: Duration = Duration::from_secs(10);

/// OS-level lifecycle signal that may invalidate live TCP/SSH sockets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemResumeEvent {
    /// OS resumed from sleep, Modern Standby, or hibernation.
    SystemWake {
        sleep_duration_hint: Option<Duration>,
    },
    /// Active network interface, IP address, VPN tunnel, or route changed.
    NetworkChanged,
}

#[derive(Default)]
struct DebounceState {
    last_wake: Option<Instant>,
    last_net: Option<Instant>,
}

struct MonitorInner {
    tx: broadcast::Sender<SystemResumeEvent>,
    debounce: Mutex<DebounceState>,
    shutdown: AtomicBool,
}

impl MonitorInner {
    fn emit(&self, event: SystemResumeEvent) -> bool {
        let now = Instant::now();
        {
            let mut db = self.debounce.lock();
            let slot = match event {
                SystemResumeEvent::SystemWake { .. } => &mut db.last_wake,
                SystemResumeEvent::NetworkChanged => &mut db.last_net,
            };
            if let Some(prev) = *slot
                && now.duration_since(prev) < DEBOUNCE_WINDOW
            {
                return false;
            }
            *slot = Some(now);
        }
        let _ = self.tx.send(event);
        true
    }
}

/// Shared cross-platform OS wake & network-change event broadcaster.
#[derive(Clone)]
pub struct SystemLifecycleMonitor {
    inner: Arc<MonitorInner>,
}

static GLOBAL_MONITOR: OnceLock<SystemLifecycleMonitor> = OnceLock::new();

impl SystemLifecycleMonitor {
    /// Returns the lazily initialized process-wide monitor (starts native watchers on first call).
    pub fn global() -> &'static Self {
        GLOBAL_MONITOR.get_or_init(Self::start_native)
    }

    /// Creates an isolated monitor with NO OS watcher threads (for deterministic unit/integration tests).
    pub fn new_for_test() -> Self {
        let (tx, _) = broadcast::channel(32);
        Self {
            inner: Arc::new(MonitorInner {
                tx,
                debounce: Mutex::new(DebounceState::default()),
                shutdown: AtomicBool::new(false),
            }),
        }
    }

    /// Subscribes to OS wake and network-change notifications.
    pub fn subscribe(&self) -> broadcast::Receiver<SystemResumeEvent> {
        self.inner.tx.subscribe()
    }

    /// Injects an event (honoring debounce), useful for both tests and external host bridges
    /// (e.g. `CONTROL_SYSTEM_WAKE` / `CONTROL_NETWORK_CHANGED`).
    pub fn emit(&self, event: SystemResumeEvent) -> bool {
        self.inner.emit(event)
    }

    /// Injects an event bypassing debounce (for immediate unit-test assertions).
    pub fn emit_immediate(&self, event: SystemResumeEvent) {
        let _ = self.inner.tx.send(event);
    }

    fn start_native() -> Self {
        let monitor = Self::new_for_test();
        spawn_clock_jump_watcher(Arc::clone(&monitor.inner));

        #[cfg(target_os = "windows")]
        windows_watcher::start(Arc::clone(&monitor.inner));

        #[cfg(target_os = "macos")]
        macos_watcher::start(Arc::clone(&monitor.inner));

        #[cfg(target_os = "linux")]
        linux_watcher::start(Arc::clone(&monitor.inner));

        monitor
    }
}

/// Lightweight wall-clock vs monotonic-clock sleep-jump watcher (all platforms).
fn spawn_clock_jump_watcher(inner: Arc<MonitorInner>) {
    let _ = std::thread::Builder::new()
        .name("pawsh-ssh-wake-clock".to_string())
        .spawn(move || {
            let tick = Duration::from_secs(5);
            let mut prev_mono = Instant::now();
            let mut prev_wall = SystemTime::now();

            while !inner.shutdown.load(Ordering::Acquire) {
                std::thread::sleep(tick);
                let now_mono = Instant::now();
                let now_wall = SystemTime::now();
                let mono_dt = now_mono.saturating_duration_since(prev_mono);
                if let Ok(wall_dt) = now_wall.duration_since(prev_wall) {
                    // On Linux CLOCK_MONOTONIC pauses during S3 suspend while SystemTime jumps;
                    // on Windows/macOS where Instant may advance during sleep, mono_dt itself
                    // jumps far beyond our 5s sleep interval.
                    let clock_skew = wall_dt.saturating_sub(mono_dt);
                    let sleep_overshoot = mono_dt.saturating_sub(tick);
                    let detected_jump = clock_skew.max(sleep_overshoot);
                    if detected_jump >= SLEEP_JUMP_THRESHOLD {
                        tracing::debug!(?detected_jump, "detected OS sleep/wake clock jump");
                        inner.emit(SystemResumeEvent::SystemWake {
                            sleep_duration_hint: Some(detected_jump),
                        });
                    }
                }
                prev_mono = now_mono;
                prev_wall = now_wall;
            }
        });
}

#[cfg(target_os = "windows")]
mod windows_watcher {
    use super::{MonitorInner, SystemResumeEvent};
    use std::ffi::c_void;
    use std::sync::Arc;
    use windows::Win32::Foundation::{HANDLE, WIN32_ERROR};
    use windows::Win32::NetworkManagement::IpHelper::{
        MIB_IPINTERFACE_ROW, MIB_NOTIFICATION_TYPE, NotifyIpInterfaceChange,
    };
    use windows::Win32::Networking::WinSock::AF_UNSPEC;
    use windows::Win32::System::Power::{
        DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, PowerRegisterSuspendResumeNotification,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        DEVICE_NOTIFY_CALLBACK, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMECRITICAL,
        PBT_APMRESUMESTANDBY, PBT_APMRESUMESUSPEND,
    };

    unsafe extern "system" fn power_callback(
        context: *const c_void,
        event_type: u32,
        _setting: *const c_void,
    ) -> u32 {
        if !context.is_null()
            && matches!(
                event_type,
                PBT_APMRESUMEAUTOMATIC
                    | PBT_APMRESUMESUSPEND
                    | PBT_APMRESUMESTANDBY
                    | PBT_APMRESUMECRITICAL
            )
        {
            // SAFETY: `context` points to a leaked process-lifetime `Arc<MonitorInner>`.
            let inner = unsafe { &*context.cast::<MonitorInner>() };
            inner.emit(SystemResumeEvent::SystemWake {
                sleep_duration_hint: None,
            });
        }
        0
    }

    unsafe extern "system" fn ip_interface_callback(
        caller_context: *const c_void,
        _row: *const MIB_IPINTERFACE_ROW,
        _notification_type: MIB_NOTIFICATION_TYPE,
    ) {
        if !caller_context.is_null() {
            // SAFETY: `caller_context` points to a leaked process-lifetime `Arc<MonitorInner>`.
            let inner = unsafe { &*caller_context.cast::<MonitorInner>() };
            inner.emit(SystemResumeEvent::NetworkChanged);
        }
    }

    pub(super) fn start(inner: Arc<MonitorInner>) {
        // Process-lifetime registration tied to the global singleton.
        let power_ctx = Arc::into_raw(Arc::clone(&inner)) as *mut c_void;
        let params = Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
            Callback: Some(power_callback),
            Context: power_ctx,
        });
        let params_ptr = Box::into_raw(params);
        let mut power_handle: *mut c_void = std::ptr::null_mut();
        // SAFETY: `params_ptr` stays valid for process lifetime; `power_handle` is a valid out-pointer.
        let pwr_err = unsafe {
            PowerRegisterSuspendResumeNotification(
                DEVICE_NOTIFY_CALLBACK,
                HANDLE(params_ptr.cast::<c_void>()),
                &raw mut power_handle,
            )
        };
        if pwr_err != WIN32_ERROR(0) {
            tracing::debug!(
                code = pwr_err.0,
                "PowerRegisterSuspendResumeNotification failed"
            );
            // SAFETY: Registration failed, so Windows will never invoke the callback and we own both raw allocations.
            unsafe {
                let _ = Box::from_raw(params_ptr);
                let _ = Arc::from_raw(power_ctx as *const MonitorInner);
            }
        }

        let net_ctx = Arc::into_raw(inner).cast::<c_void>();
        let mut net_handle = HANDLE::default();
        // SAFETY: `net_ctx` stays valid for process lifetime; `initialnotification = 0 (FALSE)` skips startup burst.
        let net_err = unsafe {
            NotifyIpInterfaceChange(
                AF_UNSPEC,
                Some(ip_interface_callback),
                Some(net_ctx),
                0,
                &raw mut net_handle,
            )
        };
        if net_err != WIN32_ERROR(0) {
            tracing::debug!(code = net_err.0, "NotifyIpInterfaceChange failed");
            // SAFETY: Registration failed, so Windows will never invoke the callback and we reclaim the leaked `Arc`.
            unsafe {
                let _ = Arc::from_raw(net_ctx.cast::<MonitorInner>());
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod macos_watcher {
    use super::{MonitorInner, SystemResumeEvent};
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::Arc;

    type CFRunLoopRef = *mut c_void;
    type CFRunLoopSourceRef = *mut c_void;
    type CFStringRef = *const c_void;
    type CFArrayRef = *const c_void;
    type SCDynamicStoreRef = *mut c_void;
    type IONotificationPortRef = *mut c_void;

    const K_IO_MESSAGE_SYSTEM_HAS_POWERED_ON: u32 = 0xE000_0300;
    const K_IO_MESSAGE_CAN_SYSTEM_SLEEP: u32 = 0xE000_0270;
    const K_IO_MESSAGE_SYSTEM_WILL_SLEEP: u32 = 0xE000_0280;

    #[repr(C)]
    struct SCDynamicStoreContext {
        version: isize,
        info: *mut c_void,
        retain: Option<extern "C" fn(*const c_void) -> *const c_void>,
        release: Option<extern "C" fn(*const c_void)>,
        copy_description: Option<extern "C" fn(*const c_void) -> CFStringRef>,
    }

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IORegisterForSystemPower(
            refcon: *mut c_void,
            the_port_ref: *mut IONotificationPortRef,
            callback: extern "C" fn(*mut c_void, u32, u32, *mut c_void),
            notifier: *mut u32,
        ) -> u32;
        fn IONotificationPortGetRunLoopSource(notify: IONotificationPortRef) -> CFRunLoopSourceRef;
        fn IOAllowPowerChange(kernel_port: u32, notification_id: isize) -> i32;
    }

    #[link(name = "SystemConfiguration", kind = "framework")]
    unsafe extern "C" {
        fn SCDynamicStoreCreate(
            allocator: *const c_void,
            name: CFStringRef,
            callout: extern "C" fn(SCDynamicStoreRef, CFArrayRef, *mut c_void),
            context: *mut SCDynamicStoreContext,
        ) -> SCDynamicStoreRef;
        fn SCDynamicStoreSetNotificationKeys(
            store: SCDynamicStoreRef,
            keys: CFArrayRef,
            patterns: CFArrayRef,
        ) -> u8;
        fn SCDynamicStoreCreateRunLoopSource(
            allocator: *const c_void,
            store: SCDynamicStoreRef,
            order: isize,
        ) -> CFRunLoopSourceRef;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFRunLoopDefaultMode: CFStringRef;
        fn CFRunLoopGetCurrent() -> CFRunLoopRef;
        fn CFRunLoopAddSource(rl: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFStringRef);
        fn CFRunLoopRun();
        fn CFStringCreateWithBytes(
            alloc: *const c_void,
            bytes: *const u8,
            num_bytes: isize,
            encoding: u32,
            is_external: u8,
        ) -> CFStringRef;
        fn CFArrayCreate(
            allocator: *const c_void,
            values: *const *const c_void,
            num_values: isize,
            callbacks: *const c_void,
        ) -> CFArrayRef;
    }

    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

    struct MacCtx {
        inner: Arc<MonitorInner>,
        root_port: std::sync::atomic::AtomicU32,
    }

    extern "C" fn power_cb(
        refcon: *mut c_void,
        _service: u32,
        message_type: u32,
        message_arg: *mut c_void,
    ) {
        if refcon.is_null() {
            return;
        }
        // SAFETY: `refcon` points to a leaked process-lifetime `Box<MacCtx>` registered with IOKit.
        let ctx = unsafe { &*refcon.cast::<MacCtx>() };
        match message_type {
            K_IO_MESSAGE_CAN_SYSTEM_SLEEP | K_IO_MESSAGE_SYSTEM_WILL_SLEEP => {
                let port = ctx.root_port.load(std::sync::atomic::Ordering::Acquire);
                if port != 0 {
                    // SAFETY: `port` is a valid IOKit root power domain port and `message_arg` is IOKit's notification ID.
                    unsafe {
                        let _ = IOAllowPowerChange(port, message_arg.addr().cast_signed());
                    }
                }
            }
            K_IO_MESSAGE_SYSTEM_HAS_POWERED_ON => {
                ctx.inner.emit(SystemResumeEvent::SystemWake {
                    sleep_duration_hint: None,
                });
            }
            _ => {}
        }
    }

    extern "C" fn net_cb(_store: SCDynamicStoreRef, _changed_keys: CFArrayRef, info: *mut c_void) {
        if !info.is_null() {
            // SAFETY: `info` points to a leaked process-lifetime `Arc<MonitorInner>` stored in `SCDynamicStoreContext`.
            let inner = unsafe { &*info.cast::<MonitorInner>() };
            inner.emit(SystemResumeEvent::NetworkChanged);
        }
    }

    pub(super) fn start(inner: Arc<MonitorInner>) {
        let _ = std::thread::Builder::new()
            .name("pawsh-ssh-macos-lifecycle".to_string())
            .spawn(move || {
                // SAFETY: Registers process-lifetime IOKit power and SystemConfiguration network
                // callbacks on a dedicated CoreFoundation run-loop thread.
                unsafe {
                    let rl = CFRunLoopGetCurrent();
                    let mac_ctx = Box::into_raw(Box::new(MacCtx {
                        inner: Arc::clone(&inner),
                        root_port: std::sync::atomic::AtomicU32::new(0),
                    }));

                    let mut notify_port: IONotificationPortRef = ptr::null_mut();
                    let mut notifier: u32 = 0;
                    let root_port = IORegisterForSystemPower(
                        mac_ctx.cast::<c_void>(),
                        &raw mut notify_port,
                        power_cb,
                        &raw mut notifier,
                    );
                    if root_port != 0 && !notify_port.is_null() {
                        (*mac_ctx)
                            .root_port
                            .store(root_port, std::sync::atomic::Ordering::Release);
                        let src = IONotificationPortGetRunLoopSource(notify_port);
                        if !src.is_null() {
                            CFRunLoopAddSource(rl, src, kCFRunLoopDefaultMode);
                        }
                    }

                    let name = b"com.pawsh.ssh.netmon";
                    let cf_name = CFStringCreateWithBytes(
                        ptr::null(),
                        name.as_ptr(),
                        isize::try_from(name.len()).unwrap_or(0),
                        K_CF_STRING_ENCODING_UTF8,
                        0,
                    );
                    let mut sc_ctx = SCDynamicStoreContext {
                        version: 0,
                        info: Arc::into_raw(inner).cast_mut().cast::<c_void>(),
                        retain: None,
                        release: None,
                        copy_description: None,
                    };
                    let store = SCDynamicStoreCreate(ptr::null(), cf_name, net_cb, &raw mut sc_ctx);
                    if !store.is_null() {
                        let k4 = b"State:/Network/Global/IPv4";
                        let k6 = b"State:/Network/Global/IPv6";
                        let cf_k4 = CFStringCreateWithBytes(
                            ptr::null(),
                            k4.as_ptr(),
                            isize::try_from(k4.len()).unwrap_or(0),
                            K_CF_STRING_ENCODING_UTF8,
                            0,
                        );
                        let cf_k6 = CFStringCreateWithBytes(
                            ptr::null(),
                            k6.as_ptr(),
                            isize::try_from(k6.len()).unwrap_or(0),
                            K_CF_STRING_ENCODING_UTF8,
                            0,
                        );
                        let keys = [cf_k4, cf_k6];
                        let cf_arr = CFArrayCreate(ptr::null(), keys.as_ptr(), 2, ptr::null());
                        SCDynamicStoreSetNotificationKeys(store, cf_arr, ptr::null());
                        let net_src = SCDynamicStoreCreateRunLoopSource(ptr::null(), store, 0);
                        if !net_src.is_null() {
                            CFRunLoopAddSource(rl, net_src, kCFRunLoopDefaultMode);
                        }
                    }

                    CFRunLoopRun();
                }
            });
    }
}

#[cfg(target_os = "linux")]
mod linux_watcher {
    use super::{MonitorInner, SystemResumeEvent};
    use std::sync::Arc;
    use std::sync::atomic::Ordering;

    pub(super) fn start(inner: Arc<MonitorInner>) {
        let _ = std::thread::Builder::new()
            .name("pawsh-ssh-netlink".to_string())
            .spawn(move || {
                // SAFETY: Opens and reads from a dedicated AF_NETLINK route socket owned exclusively
                // by this background thread, closing the descriptor before returning.
                unsafe {
                    let fd = libc::socket(
                        libc::AF_NETLINK,
                        libc::SOCK_RAW | libc::SOCK_CLOEXEC,
                        libc::NETLINK_ROUTE,
                    );
                    if fd < 0 {
                        tracing::debug!(
                            "failed to open AF_NETLINK route socket for network monitor"
                        );
                        return;
                    }

                    let mut addr: libc::sockaddr_nl = std::mem::zeroed();
                    addr.nl_family = u16::try_from(libc::AF_NETLINK).unwrap_or(0);
                    addr.nl_groups = (libc::RTMGRP_LINK
                        | libc::RTMGRP_IPV4_IFADDR
                        | libc::RTMGRP_IPV6_IFADDR
                        | libc::RTMGRP_IPV4_ROUTE
                        | libc::RTMGRP_IPV6_ROUTE)
                        .cast_unsigned();

                    if libc::bind(
                        fd,
                        (&raw const addr).cast::<libc::sockaddr>(),
                        libc::socklen_t::try_from(size_of::<libc::sockaddr_nl>()).unwrap_or(0),
                    ) < 0
                    {
                        tracing::debug!("failed to bind AF_NETLINK route socket");
                        libc::close(fd);
                        return;
                    }

                    let mut buf = [0u8; 4096];
                    while !inner.shutdown.load(Ordering::Acquire) {
                        let n = libc::recv(fd, buf.as_mut_ptr().cast(), buf.len(), 0);
                        if n > 0 {
                            inner.emit(SystemResumeEvent::NetworkChanged);
                        } else if n < 0 {
                            let err = std::io::Error::last_os_error();
                            if err.kind() == std::io::ErrorKind::Interrupted {
                                continue;
                            }
                            break;
                        }
                    }
                    libc::close(fd);
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn lifecycle_monitor_debounces_burst_events_by_kind() {
        let mon = SystemLifecycleMonitor::new_for_test();
        let mut rx = mon.subscribe();

        assert!(mon.emit(SystemResumeEvent::NetworkChanged));
        // Second NetworkChanged within 300ms is debounced.
        assert!(!mon.emit(SystemResumeEvent::NetworkChanged));
        // Distinct event kind (SystemWake) is NOT blocked by NetworkChanged debounce.
        assert!(mon.emit(SystemResumeEvent::SystemWake {
            sleep_duration_hint: Some(Duration::from_secs(60))
        }));

        assert_eq!(rx.recv().await.unwrap(), SystemResumeEvent::NetworkChanged);
        assert_eq!(
            rx.recv().await.unwrap(),
            SystemResumeEvent::SystemWake {
                sleep_duration_hint: Some(Duration::from_secs(60))
            }
        );
    }
}
