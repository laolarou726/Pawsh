//! Native pure-Rust OS HID transport backends for FIDO2 CTAP2:
//! - **Linux**: pure-Rust `/dev/hidraw*` enumeration + sysfs USB HID Report Descriptor parser
//!   matching FIDO Usage Page `0xF1D0`, Usage `0x01`, using `O_NONBLOCK | O_CLOEXEC` + `libc::poll`.
//! - **macOS**: pure-Rust FFI directly to system `IOKit.framework` (`IOHIDManager` / `IOHIDDevice`)
//!   + `CoreFoundation.framework` (already linked by GPUI, zero C toolchain / CMake / libhidapi!).

#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::agent::ctap2_hid::{
    Ctap2Client, Ctap2Error, Ctap2Hooks, CtapHidTransport, HID_REPORT_LEN,
};
use crate::agent::ctap2_hid::{FIDO_USAGE_PAGE, FIDO_USAGE_U2F};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::agent::fido2::{HardwareAssertion, SecurityKeyHandle};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::credentials::SecretString;

/// Parses a raw USB HID Report Descriptor and returns `true` when it declares FIDO Alliance
/// Usage Page `0xF1D0` and FIDO U2F/CTAP2 Usage `0x01`.
pub fn hid_report_descriptor_is_fido(desc: &[u8]) -> bool {
    let mut pos = 0usize;
    let mut current_usage_page: u32 = 0;
    let mut saw_fido_page = false;
    let mut saw_fido_usage = false;

    while pos < desc.len() {
        let prefix = desc[pos];
        pos += 1;
        if prefix == 0xFE {
            // Long item: next byte is data size, following byte is long item tag.
            let Some(&data_len) = desc.get(pos) else {
                break;
            };
            pos = pos.saturating_add(2).saturating_add(usize::from(data_len));
            continue;
        }
        let size_code = prefix & 0x03;
        let data_len = match size_code {
            0 => 0,
            1 => 1,
            2 => 2,
            _ => 4,
        };
        let item_type = (prefix >> 2) & 0x03;
        let tag = (prefix >> 4) & 0x0F;

        let Some(data) = desc.get(pos..pos.saturating_add(data_len)) else {
            break;
        };
        pos += data_len;

        let mut val: u32 = 0;
        for (i, &b) in data.iter().enumerate() {
            val |= u32::from(b) << (i * 8);
        }

        // Global item (type 1), Tag 0 = Usage Page.
        if item_type == 1 && tag == 0 {
            current_usage_page = val;
            if current_usage_page == u32::from(FIDO_USAGE_PAGE) {
                saw_fido_page = true;
            }
        }
        // Local item (type 2), Tag 0 = Usage.
        if item_type == 2 && tag == 0 {
            let effective_page = if data_len == 4 {
                val >> 16
            } else {
                current_usage_page
            };
            let usage_id = val & 0xFFFF;
            if effective_page == u32::from(FIDO_USAGE_PAGE) && usage_id == u32::from(FIDO_USAGE_U2F)
            {
                saw_fido_page = true;
                saw_fido_usage = true;
            }
        }
    }

    saw_fido_page && saw_fido_usage
}

/// Runs a blocking FIDO2 CTAP2 `GetAssertion` across all currently attached native USB HID
/// FIDO2 security keys on Linux or macOS.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn get_assertion_native_blocking(
    handle: &SecurityKeyHandle,
    to_sign: &[u8],
    pin: Option<&SecretString>,
    hooks: &Ctap2Hooks,
) -> Result<HardwareAssertion, Ctap2Error> {
    #[cfg(target_os = "linux")]
    let devices = linux_hidraw::enumerate_fido_devices()?;

    #[cfg(target_os = "macos")]
    let devices = macos_iokit::enumerate_fido_devices()?;

    if devices.is_empty() {
        return Err(Ctap2Error::NoDevice);
    }

    let mut last_err: Option<Ctap2Error> = None;
    for dev in devices {
        let mut client = match Ctap2Client::open(dev, hooks.control_timeout) {
            Ok(c) => c,
            Err(err) => {
                last_err = Some(err);
                continue;
            }
        };
        match client.get_assertion(handle, to_sign, pin, hooks) {
            Ok(assertion) => return Ok(assertion),
            Err(Ctap2Error::NoCredentials) => {
                last_err = Some(Ctap2Error::NoCredentials);
            }
            Err(err) => return Err(err),
        }
    }

    Err(last_err.unwrap_or(Ctap2Error::NoDevice))
}

#[cfg(target_os = "linux")]
mod linux_hidraw {
    use super::{Ctap2Error, CtapHidTransport, HID_REPORT_LEN, hid_report_descriptor_is_fido};
    use std::fs::{File, OpenOptions};
    use std::io::{Read, Write};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::PathBuf;
    use std::time::Duration;

    pub(super) struct LinuxHidrawDevice {
        name: String,
        file: File,
    }

    pub(super) fn enumerate_fido_devices() -> Result<Vec<LinuxHidrawDevice>, Ctap2Error> {
        let mut out = Vec::new();
        let Ok(entries) = std::fs::read_dir("/sys/class/hidraw") else {
            return Ok(out);
        };
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.starts_with("hidraw"))
            .collect();
        names.sort();

        for name in names {
            let desc_path = PathBuf::from("/sys/class/hidraw")
                .join(&name)
                .join("device/report_descriptor");
            let Ok(desc) = std::fs::read(&desc_path) else {
                continue;
            };
            if !hid_report_descriptor_is_fido(&desc) {
                continue;
            }
            let dev_path = PathBuf::from("/dev").join(&name);
            let file = match OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
                .open(&dev_path)
            {
                Ok(f) => f,
                Err(err) => {
                    tracing::debug!(path = %dev_path.display(), %err, "skipping unreadable FIDO hidraw device");
                    continue;
                }
            };
            out.push(LinuxHidrawDevice {
                name: dev_path.display().to_string(),
                file,
            });
        }
        Ok(out)
    }

    impl CtapHidTransport for LinuxHidrawDevice {
        fn device_name(&self) -> &str {
            &self.name
        }

        fn write_packet(&mut self, packet: &[u8; HID_REPORT_LEN]) -> Result<(), Ctap2Error> {
            // Linux hidraw expects a leading Report ID byte (`0x00` for unnumbered FIDO reports).
            let mut buf = [0u8; HID_REPORT_LEN + 1];
            buf[0] = 0x00;
            buf[1..].copy_from_slice(packet);
            self.file
                .write_all(&buf)
                .map_err(|e| Ctap2Error::Io(format!("hidraw write failed ({}): {e}", self.name)))
        }

        fn read_packet(
            &mut self,
            timeout: Duration,
        ) -> Result<Option<[u8; HID_REPORT_LEN]>, Ctap2Error> {
            let timeout_ms = i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX);
            let mut pfd = libc::pollfd {
                fd: self.file.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: `pfd` is a valid single-element `pollfd` pointing to an open file descriptor.
            let ready = unsafe { libc::poll(&raw mut pfd, 1, timeout_ms) };
            if ready == 0 {
                return Ok(None);
            }
            if ready < 0 {
                let err = std::io::Error::last_os_error();
                if err.kind() == std::io::ErrorKind::Interrupted {
                    return Ok(None);
                }
                return Err(Ctap2Error::Io(format!(
                    "hidraw poll failed ({}): {err}",
                    self.name
                )));
            }
            if (pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
                return Err(Ctap2Error::Io(format!(
                    "FIDO security key disconnected ({})",
                    self.name
                )));
            }
            let mut pkt = [0u8; HID_REPORT_LEN];
            match self.file.read(&mut pkt) {
                Ok(n) if n == HID_REPORT_LEN => Ok(Some(pkt)),
                Ok(0) => Err(Ctap2Error::Io(format!(
                    "unexpected EOF reading {}",
                    self.name
                ))),
                Ok(_) => Ok(Some(pkt)),
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => Ok(None),
                Err(err) => Err(Ctap2Error::Io(format!(
                    "hidraw read failed ({}): {err}",
                    self.name
                ))),
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod macos_iokit {
    use super::{Ctap2Error, CtapHidTransport, FIDO_USAGE_PAGE, FIDO_USAGE_U2F, HID_REPORT_LEN};
    use objc2_core_foundation::{CFDictionary, CFNumber, CFString, CFType};
    use parking_lot::Mutex;
    use std::collections::VecDeque;
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    type IOReturn = i32;
    type IOOptionBits = u32;
    type IOHIDReportType = u32;
    type CFIndex = isize;
    type IOHIDManagerRef = *mut c_void;
    type IOHIDDeviceRef = *mut c_void;
    type CFSetRef = *const c_void;
    type CFRunLoopRef = *mut c_void;
    type CFStringRef = *const c_void;

    const K_IO_RETURN_SUCCESS: IOReturn = 0;
    const K_IO_HID_OPTIONS_TYPE_NONE: IOOptionBits = 0;
    const K_IO_HID_REPORT_TYPE_OUTPUT: IOHIDReportType = 1;

    type IOHIDReportCallback = unsafe extern "C" fn(
        context: *mut c_void,
        result: IOReturn,
        sender: *mut c_void,
        report_type: IOHIDReportType,
        report_id: u32,
        report: *mut u8,
        report_length: CFIndex,
    );

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOHIDManagerCreate(allocator: *const c_void, options: IOOptionBits) -> IOHIDManagerRef;
        fn IOHIDManagerSetDeviceMatching(manager: IOHIDManagerRef, matching: *const c_void);
        fn IOHIDManagerOpen(manager: IOHIDManagerRef, options: IOOptionBits) -> IOReturn;
        fn IOHIDManagerClose(manager: IOHIDManagerRef, options: IOOptionBits) -> IOReturn;
        fn IOHIDManagerCopyDevices(manager: IOHIDManagerRef) -> CFSetRef;
        fn IOHIDDeviceOpen(device: IOHIDDeviceRef, options: IOOptionBits) -> IOReturn;
        fn IOHIDDeviceClose(device: IOHIDDeviceRef, options: IOOptionBits) -> IOReturn;
        fn IOHIDDeviceSetReport(
            device: IOHIDDeviceRef,
            report_type: IOHIDReportType,
            report_id: CFIndex,
            report: *const u8,
            report_length: CFIndex,
        ) -> IOReturn;
        fn IOHIDDeviceRegisterInputReportCallback(
            device: IOHIDDeviceRef,
            report: *mut u8,
            report_length: CFIndex,
            callback: Option<IOHIDReportCallback>,
            context: *mut c_void,
        );
        fn IOHIDDeviceScheduleWithRunLoop(
            device: IOHIDDeviceRef,
            run_loop: CFRunLoopRef,
            run_loop_mode: CFStringRef,
        );
        fn IOHIDDeviceUnscheduleFromRunLoop(
            device: IOHIDDeviceRef,
            run_loop: CFRunLoopRef,
            run_loop_mode: CFStringRef,
        );
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFRunLoopDefaultMode: CFStringRef;
        fn CFRetain(cf: *const c_void) -> *const c_void;
        fn CFRelease(cf: *const c_void);
        fn CFSetGetCount(the_set: CFSetRef) -> CFIndex;
        fn CFSetGetValues(the_set: CFSetRef, values: *mut *const c_void);
        fn CFRunLoopGetCurrent() -> CFRunLoopRef;
        fn CFRunLoopRunInMode(
            mode: CFStringRef,
            seconds: f64,
            return_after_source_handled: u8,
        ) -> i32;
    }

    struct CallbackQueue {
        packets: Mutex<VecDeque<[u8; HID_REPORT_LEN]>>,
    }

    unsafe extern "C" fn input_report_callback(
        context: *mut c_void,
        result: IOReturn,
        _sender: *mut c_void,
        _report_type: IOHIDReportType,
        _report_id: u32,
        report: *mut u8,
        report_length: CFIndex,
    ) {
        if result != K_IO_RETURN_SUCCESS
            || context.is_null()
            || report.is_null()
            || report_length <= 0
        {
            return;
        }
        // SAFETY: `context` points to a live boxed `CallbackQueue` owned by `MacOsIokitHidDevice`
        // for the full duration of the callback registration (unregistered in `Drop` before freeing).
        let queue = unsafe { &*context.cast::<CallbackQueue>() };
        let copy_len = usize::try_from(report_length)
            .unwrap_or(0)
            .min(HID_REPORT_LEN);
        let mut pkt = [0u8; HID_REPORT_LEN];
        // SAFETY: `report` is a valid buffer of at least `report_length` bytes provided by IOKit.
        let src = unsafe { std::slice::from_raw_parts(report, copy_len) };
        pkt[..copy_len].copy_from_slice(src);
        queue.packets.lock().push_back(pkt);
    }

    /// Pure-Rust macOS `IOKit.framework` FIDO2 HID device wrapper.
    ///
    /// Created and used strictly on a single `spawn_blocking` thread matching its `CFRunLoop`.
    /// Field order matters: `_manager` is declared LAST so `MacOsIokitHidDevice::drop` unregisters,
    /// unschedules, closes, and releases `self.device` BEFORE the final `Arc<ManagerGuard>` drops
    /// and calls `IOHIDManagerClose` + `CFRelease`.
    pub(super) struct MacOsIokitHidDevice {
        name: String,
        device: IOHIDDeviceRef,
        run_loop: CFRunLoopRef,
        _report_buf: Box<[u8; HID_REPORT_LEN]>,
        queue: Box<CallbackQueue>,
        _manager: Arc<ManagerGuard>,
    }

    struct ManagerGuard(IOHIDManagerRef);

    // SAFETY: `ManagerGuard` is created, retained by `MacOsIokitHidDevice` instances, and dropped
    // strictly on the single blocking thread running `get_assertion_native_blocking`; the inner
    // `IOHIDManagerRef` is never mutated or dereferenced concurrently across threads.
    unsafe impl Send for ManagerGuard {}
    // SAFETY: `ManagerGuard` exposes no shared access or interior mutability; its `IOHIDManagerRef`
    // is only touched inside `Drop` once the final `Arc<ManagerGuard>` releases on the blocking thread.
    unsafe impl Sync for ManagerGuard {}

    impl Drop for ManagerGuard {
        fn drop(&mut self) {
            // SAFETY: `self.0` is a valid retained `IOHIDManagerRef` created by `IOHIDManagerCreate`.
            // Because every `MacOsIokitHidDevice` holds an `Arc<ManagerGuard>` as its last field,
            // this only runs after all child `IOHIDDeviceRef` handles have been closed and released.
            unsafe {
                let _ = IOHIDManagerClose(self.0, K_IO_HID_OPTIONS_TYPE_NONE);
                CFRelease(self.0.cast_const());
            }
        }
    }

    struct SetGuard(CFSetRef);
    impl Drop for SetGuard {
        fn drop(&mut self) {
            // SAFETY: `self.0` is an owned non-null `CFSetRef` returned by `IOHIDManagerCopyDevices`.
            unsafe {
                CFRelease(self.0);
            }
        }
    }

    // SAFETY: `MacOsIokitHidDevice` (and its shared `Arc<ManagerGuard>`) is constructed, driven,
    // and dropped strictly within a single blocking thread (`get_assertion_native_blocking`),
    // never shared across threads concurrently.
    unsafe impl Send for MacOsIokitHidDevice {}

    impl Drop for MacOsIokitHidDevice {
        fn drop(&mut self) {
            // SAFETY: Unregister the callback and unschedule from the run loop BEFORE closing and
            // releasing the device so `_report_buf` and `queue` outlive any possible IOKit callback.
            unsafe {
                IOHIDDeviceRegisterInputReportCallback(
                    self.device,
                    ptr::null_mut(),
                    0,
                    None,
                    ptr::null_mut(),
                );
                IOHIDDeviceUnscheduleFromRunLoop(self.device, self.run_loop, kCFRunLoopDefaultMode);
                let _ = IOHIDDeviceClose(self.device, K_IO_HID_OPTIONS_TYPE_NONE);
                CFRelease(self.device.cast_const());
            }
        }
    }

    pub(super) fn enumerate_fido_devices() -> Result<Vec<MacOsIokitHidDevice>, Ctap2Error> {
        // SAFETY: Passing NULL allocator uses `kCFAllocatorDefault` per CoreFoundation contract.
        let manager = unsafe { IOHIDManagerCreate(ptr::null(), K_IO_HID_OPTIONS_TYPE_NONE) };
        if manager.is_null() {
            return Err(Ctap2Error::Io(
                "IOHIDManagerCreate returned null".to_string(),
            ));
        }
        let mgr_guard = Arc::new(ManagerGuard(manager));

        let key_page = CFString::from_str("DeviceUsagePage");
        let key_usage = CFString::from_str("DeviceUsage");
        let val_page = CFNumber::new_i32(i32::from(FIDO_USAGE_PAGE));
        let val_usage = CFNumber::new_i32(i32::from(FIDO_USAGE_U2F));
        let matching = CFDictionary::<CFString, CFType>::from_slices(
            &[&key_page, &key_usage],
            &[&val_page, &val_usage],
        );

        // SAFETY: `manager` is a valid `IOHIDManagerRef` and `matching` is a valid `CFDictionaryRef`.
        unsafe {
            IOHIDManagerSetDeviceMatching(manager, ptr::from_ref(matching.as_opaque()).cast());
        }
        // SAFETY: `manager` is a valid `IOHIDManagerRef`.
        let open_res = unsafe { IOHIDManagerOpen(manager, K_IO_HID_OPTIONS_TYPE_NONE) };
        if open_res != K_IO_RETURN_SUCCESS {
            return Err(Ctap2Error::Io(format!(
                "IOHIDManagerOpen failed (IOReturn 0x{:08x})",
                open_res.cast_unsigned()
            )));
        }

        // SAFETY: `manager` is open; `IOHIDManagerCopyDevices` returns an owned `CFSetRef` or null.
        let devices_set = unsafe { IOHIDManagerCopyDevices(manager) };
        if devices_set.is_null() {
            return Ok(Vec::new());
        }
        let _set_guard = SetGuard(devices_set);

        // SAFETY: `devices_set` is a valid non-null `CFSetRef`.
        let count_raw = unsafe { CFSetGetCount(devices_set) };
        let count = usize::try_from(count_raw).unwrap_or(0);
        if count == 0 {
            return Ok(Vec::new());
        }

        let mut raw_ptrs = vec![ptr::null::<c_void>(); count];
        // SAFETY: `raw_ptrs` has capacity for exactly `count` pointers.
        unsafe {
            CFSetGetValues(devices_set, raw_ptrs.as_mut_ptr());
        }

        // SAFETY: `CFRunLoopGetCurrent` always returns a valid run loop for the calling thread.
        let run_loop = unsafe { CFRunLoopGetCurrent() };
        let mut opened = Vec::new();

        for (idx, dev_ptr) in raw_ptrs.into_iter().enumerate() {
            if dev_ptr.is_null() {
                continue;
            }
            // SAFETY: Retaining `dev_ptr` before releasing the set keeps the `IOHIDDeviceRef` valid.
            let retained = unsafe { CFRetain(dev_ptr) }.cast_mut();
            // SAFETY: `retained` is a valid retained `IOHIDDeviceRef`.
            let dev_open = unsafe { IOHIDDeviceOpen(retained, K_IO_HID_OPTIONS_TYPE_NONE) };
            if dev_open != K_IO_RETURN_SUCCESS {
                // SAFETY: Release our retained reference on open failure.
                unsafe {
                    CFRelease(retained.cast_const());
                }
                continue;
            }

            let mut report_buf = Box::new([0u8; HID_REPORT_LEN]);
            let queue = Box::new(CallbackQueue {
                packets: Mutex::new(VecDeque::new()),
            });

            // SAFETY: Both `report_buf` and `queue` are heap-boxed and remain at stable addresses
            // inside `MacOsIokitHidDevice` until `Drop` unregisters the callback before freeing them.
            unsafe {
                IOHIDDeviceRegisterInputReportCallback(
                    retained,
                    report_buf.as_mut_ptr(),
                    CFIndex::try_from(HID_REPORT_LEN).unwrap_or(64),
                    Some(input_report_callback),
                    ptr::from_ref(queue.as_ref()).cast_mut().cast(),
                );
                IOHIDDeviceScheduleWithRunLoop(retained, run_loop, kCFRunLoopDefaultMode);
            }

            opened.push(MacOsIokitHidDevice {
                name: format!("IOKit FIDO2 HID #{idx}"),
                device: retained,
                run_loop,
                _report_buf: report_buf,
                queue,
                _manager: Arc::clone(&mgr_guard),
            });
        }

        Ok(opened)
    }

    impl CtapHidTransport for MacOsIokitHidDevice {
        fn device_name(&self) -> &str {
            &self.name
        }

        fn write_packet(&mut self, packet: &[u8; HID_REPORT_LEN]) -> Result<(), Ctap2Error> {
            // SAFETY: `self.device` is open and `packet` is a valid 64-byte slice for the call.
            let res = unsafe {
                IOHIDDeviceSetReport(
                    self.device,
                    K_IO_HID_REPORT_TYPE_OUTPUT,
                    0,
                    packet.as_ptr(),
                    CFIndex::try_from(HID_REPORT_LEN).unwrap_or(64),
                )
            };
            if res != K_IO_RETURN_SUCCESS {
                return Err(Ctap2Error::Io(format!(
                    "IOHIDDeviceSetReport failed on {} (IOReturn 0x{:08x})",
                    self.name,
                    res.cast_unsigned()
                )));
            }
            Ok(())
        }

        fn read_packet(
            &mut self,
            timeout: Duration,
        ) -> Result<Option<[u8; HID_REPORT_LEN]>, Ctap2Error> {
            let queued = self.queue.packets.lock().pop_front();
            if let Some(pkt) = queued {
                return Ok(Some(pkt));
            }
            let deadline = Instant::now() + timeout;
            loop {
                let now = Instant::now();
                if now >= deadline {
                    return Ok(None);
                }
                let secs = (deadline - now).as_secs_f64().min(0.05);
                // SAFETY: Running the thread's current CFRunLoop in default mode dispatches any
                // queued input report callbacks registered on this same thread.
                unsafe {
                    let _ = CFRunLoopRunInMode(kCFRunLoopDefaultMode, secs, 1);
                }
                let next_pkt = self.queue.packets.lock().pop_front();
                if let Some(pkt) = next_pkt {
                    return Ok(Some(pkt));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hid_report_descriptor_parser_identifies_fido_keys_and_rejects_keyboards() {
        // Standard FIDO U2F/CTAP2 HID report descriptor: Usage Page 0xF1D0, Usage 0x01
        let fido_desc = [
            0x06, 0xD0, 0xF1, // Usage Page (FIDO Alliance 0xF1D0)
            0x09, 0x01, // Usage (U2F Authenticator Device 0x01)
            0xA1, 0x01, // Collection (Application)
            0xC0, // End Collection
        ];
        assert!(hid_report_descriptor_is_fido(&fido_desc));

        // Standard USB Keyboard descriptor: Usage Page 0x01 (Generic Desktop), Usage 0x06 (Keyboard)
        let kbd_desc = [0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0xC0];
        assert!(!hid_report_descriptor_is_fido(&kbd_desc));

        // FIDO Usage Page with wrong Usage (0x02) must not match
        let wrong_usage = [0x06, 0xD0, 0xF1, 0x09, 0x02];
        assert!(!hid_report_descriptor_is_fido(&wrong_usage));
    }
}
