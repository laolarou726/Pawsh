//! Zero-dependency cross-platform OS serial port FFI wrappers & port discovery.
//!
//! - Windows (`#[cfg(windows)]`): minimal direct `kernel32` + `advapi32` FFI
//!   (`CreateFileW` with `FILE_FLAG_OVERLAPPED`, `GetCommState`/`SetCommState` DCB,
//!   `SetCommTimeouts`, `EscapeCommFunction` for DTR/RTS, `SetCommBreak`/`ClearCommBreak`,
//!   overlapped `ReadFile`/`WriteFile` with instant stop-event wakeup, and
//!   `HKLM\HARDWARE\DEVICEMAP\SERIALCOMM` + `QueryDosDeviceW` COM port discovery).
//! - Unix (`#[cfg(unix)]`): minimal direct POSIX `termios` FFI (`open`, `tcgetattr`/`tcsetattr`,
//!   `TIOCMGET`/`TIOCMSET` for DTR/RTS, `tcsendbreak`, `poll` with wakeup pipe, and
//!   `/dev/ttyUSB*`/`/dev/ttyACM*`/`/dev/ttyS*`/`/dev/cu.*` scanning).
//!
//! Zero external FFI crates, zero libudev, zero C/C++ build dependencies.

use crate::config::{DiscoveredSerialPort, SerialProfile};
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Platform-independent safe handle to an open OS serial port supporting concurrent read,
/// write, live DTR/RTS signal toggling, break signaling, and immediate cancellation on close.
pub struct OsSerialPort {
    inner: platform::PlatformSerialPort,
    closed: Arc<AtomicBool>,
}

impl OsSerialPort {
    /// Opens and configures an OS serial port according to `profile`.
    pub fn open(profile: &SerialProfile) -> io::Result<Self> {
        profile
            .validate()
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidInput, err.to_string()))?;
        let inner = platform::PlatformSerialPort::open(profile)?;
        Ok(Self {
            inner,
            closed: Arc::new(AtomicBool::new(false)),
        })
    }

    /// Reads available bytes into `buf`. Returns `Ok(0)` once closed.
    pub fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        if self.closed.load(Ordering::Acquire) {
            return Ok(0);
        }
        self.inner.read(buf, &self.closed)
    }

    /// Writes all bytes in `data` to the serial port.
    pub fn write_all(&self, data: &[u8]) -> io::Result<()> {
        if self.closed.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "serial port is closed",
            ));
        }
        self.inner.write_all(data)
    }

    /// Asserts or deasserts the DTR (Data Terminal Ready) modem control signal live.
    pub fn set_dtr(&self, level: bool) -> io::Result<()> {
        if self.closed.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "serial port is closed",
            ));
        }
        self.inner.set_dtr(level)
    }

    /// Asserts or deasserts the RTS (Request To Send) modem control signal live.
    pub fn set_rts(&self, level: bool) -> io::Result<()> {
        if self.closed.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "serial port is closed",
            ));
        }
        self.inner.set_rts(level)
    }

    /// Transmits a short serial line break signal (~250ms).
    pub fn send_break(&self) -> io::Result<()> {
        if self.closed.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "serial port is closed",
            ));
        }
        self.inner.send_break()
    }

    /// Signals any blocked read to wake up immediately and marks the port closed.
    pub fn signal_close(&self) {
        self.closed.store(true, Ordering::Release);
        self.inner.signal_close();
    }
}

/// Discovers locally attached serial ports sorted deterministically (numerical order for `COM*`).
pub fn discover_serial_ports() -> Vec<DiscoveredSerialPort> {
    platform::discover_serial_ports()
}

/// Extracts numeric suffix from `COM<n>` for natural numerical ordering (`COM2` < `COM10`).
pub(crate) fn port_sort_key(port: &str) -> (u8, u32, String) {
    let upper = port.to_ascii_uppercase();
    if let Some(rest) = upper.strip_prefix("COM")
        && let Ok(num) = rest.parse::<u32>()
    {
        return (0, num, upper);
    }
    if port.starts_with("/dev/cu.usb") || port.starts_with("/dev/ttyUSB") {
        return (1, 0, port.to_string());
    }
    if port.starts_with("/dev/ttyACM") {
        return (2, 0, port.to_string());
    }
    if port.starts_with("/dev/cu.") {
        return (3, 0, port.to_string());
    }
    (4, 0, port.to_string())
}

#[cfg(windows)]
mod platform {
    use super::port_sort_key;
    use crate::config::{
        DiscoveredSerialPort, FlowControl, Parity, SerialProfile, StopBits,
        format_windows_device_path, is_windows_com_name,
    };
    use std::collections::BTreeMap;
    use std::ffi::{OsStr, OsString, c_void};
    use std::io;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::ptr;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    type Handle = *mut c_void;
    type Hkey = *mut c_void;
    type Bool = i32;

    const INVALID_HANDLE_VALUE: Handle = (-1isize) as Handle;
    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const OPEN_EXISTING: u32 = 3;
    const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
    const ERROR_IO_PENDING: i32 = 997;
    const ERROR_OPERATION_ABORTED: i32 = 995;
    const ERROR_INSUFFICIENT_BUFFER: i32 = 122;
    const ERROR_NO_MORE_ITEMS: i32 = 259;
    const WAIT_OBJECT_0: u32 = 0;
    const WAIT_OBJECT_1: u32 = 1;
    const INFINITE: u32 = 0xFFFF_FFFF;

    // EscapeCommFunction codes
    const SETRTS: u32 = 3;
    const CLRRTS: u32 = 4;
    const SETDTR: u32 = 5;
    const CLRDTR: u32 = 6;

    // PurgeComm flags
    const PURGE_TXABORT: u32 = 0x0001;
    const PURGE_RXABORT: u32 = 0x0002;
    const PURGE_TXCLEAR: u32 = 0x0004;
    const PURGE_RXCLEAR: u32 = 0x0008;

    // DCB parity & stop bit constants
    const NOPARITY: u8 = 0;
    const ODDPARITY: u8 = 1;
    const EVENPARITY: u8 = 2;
    const ONESTOPBIT: u8 = 0;
    const TWOSTOPBITS: u8 = 2;

    // DCB flag bitmasks
    const DCB_F_BINARY: u32 = 1 << 0;
    const DCB_F_PARITY: u32 = 1 << 1;
    const DCB_F_OUTX_CTS_FLOW: u32 = 1 << 2;
    const DCB_F_OUTX_DSR_FLOW: u32 = 1 << 3;
    const DCB_DTR_CONTROL_MASK: u32 = 0b11 << 4;
    const DCB_DTR_CONTROL_ENABLE: u32 = 1 << 4;
    const DCB_F_DSR_SENSITIVITY: u32 = 1 << 6;
    const DCB_F_OUTX: u32 = 1 << 8;
    const DCB_F_INX: u32 = 1 << 9;
    const DCB_F_ERROR_CHAR: u32 = 1 << 10;
    const DCB_F_NULL: u32 = 1 << 11;
    const DCB_RTS_CONTROL_MASK: u32 = 0b11 << 12;
    const DCB_RTS_CONTROL_ENABLE: u32 = 1 << 12;
    const DCB_RTS_CONTROL_HANDSHAKE: u32 = 2 << 12;
    const DCB_F_ABORT_ON_ERROR: u32 = 1 << 14;

    // Registry constants
    const HKEY_LOCAL_MACHINE: Hkey = 0x8000_0002usize as Hkey;
    const KEY_READ: u32 = 0x0002_0019;
    const REG_SZ: u32 = 1;

    #[repr(C)]
    #[derive(Clone, Copy, Debug)]
    pub(crate) struct Dcb {
        pub length: u32,
        pub baud_rate: u32,
        pub flags: u32,
        pub w_reserved: u16,
        pub xon_lim: u16,
        pub xoff_lim: u16,
        pub byte_size: u8,
        pub parity: u8,
        pub stop_bits: u8,
        pub xon_char: i8,
        pub xoff_char: i8,
        pub error_char: i8,
        pub eof_char: i8,
        pub evt_char: i8,
        pub w_reserved1: u16,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug)]
    struct CommTimeouts {
        read_interval_timeout: u32,
        read_total_timeout_multiplier: u32,
        read_total_timeout_constant: u32,
        write_total_timeout_multiplier: u32,
        write_total_timeout_constant: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        h_event: Handle,
    }

    impl Overlapped {
        fn with_event(h_event: Handle) -> Self {
            Self {
                internal: 0,
                internal_high: 0,
                offset: 0,
                offset_high: 0,
                h_event,
            }
        }
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateFileW(
            lp_file_name: *const u16,
            dw_desired_access: u32,
            dw_share_mode: u32,
            lp_security_attributes: *mut c_void,
            dw_creation_disposition: u32,
            dw_flags_and_attributes: u32,
            h_template_file: Handle,
        ) -> Handle;
        fn CloseHandle(h_object: Handle) -> Bool;
        fn GetCommState(h_file: Handle, lp_dcb: *mut Dcb) -> Bool;
        fn SetCommState(h_file: Handle, lp_dcb: *const Dcb) -> Bool;
        fn SetCommTimeouts(h_file: Handle, lp_comm_timeouts: *const CommTimeouts) -> Bool;
        fn SetupComm(h_file: Handle, dw_in_queue: u32, dw_out_queue: u32) -> Bool;
        fn PurgeComm(h_file: Handle, dw_flags: u32) -> Bool;
        fn EscapeCommFunction(h_file: Handle, dw_func: u32) -> Bool;
        fn SetCommBreak(h_file: Handle) -> Bool;
        fn ClearCommBreak(h_file: Handle) -> Bool;
        fn ReadFile(
            h_file: Handle,
            lp_buffer: *mut c_void,
            n_number_of_bytes_to_read: u32,
            lp_number_of_bytes_read: *mut u32,
            lp_overlapped: *mut Overlapped,
        ) -> Bool;
        fn WriteFile(
            h_file: Handle,
            lp_buffer: *const c_void,
            n_number_of_bytes_to_write: u32,
            lp_number_of_bytes_written: *mut u32,
            lp_overlapped: *mut Overlapped,
        ) -> Bool;
        fn CreateEventW(
            lp_event_attributes: *mut c_void,
            b_manual_reset: Bool,
            b_initial_state: Bool,
            lp_name: *const u16,
        ) -> Handle;
        fn SetEvent(h_event: Handle) -> Bool;
        fn ResetEvent(h_event: Handle) -> Bool;
        fn WaitForSingleObject(h_handle: Handle, dw_milliseconds: u32) -> u32;
        fn WaitForMultipleObjects(
            n_count: u32,
            lp_handles: *const Handle,
            b_wait_all: Bool,
            dw_milliseconds: u32,
        ) -> u32;
        fn GetOverlappedResult(
            h_file: Handle,
            lp_overlapped: *const Overlapped,
            lp_number_of_bytes_transferred: *mut u32,
            b_wait: Bool,
        ) -> Bool;
        fn CancelIoEx(h_file: Handle, lp_overlapped: *const Overlapped) -> Bool;
        fn QueryDosDeviceW(
            lp_device_name: *const u16,
            lp_target_path: *mut u16,
            ucch_max: u32,
        ) -> u32;
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegOpenKeyExW(
            h_key: Hkey,
            lp_sub_key: *const u16,
            ul_options: u32,
            sam_desired: u32,
            phk_result: *mut Hkey,
        ) -> i32;
        fn RegEnumValueW(
            h_key: Hkey,
            dw_index: u32,
            lp_value_name: *mut u16,
            lpcch_value_name: *mut u32,
            lp_reserved: *mut u32,
            lp_type: *mut u32,
            lp_data: *mut u8,
            lpcb_data: *mut u32,
        ) -> i32;
        fn RegCloseKey(h_key: Hkey) -> i32;
    }

    pub(crate) fn configure_dcb(dcb: &mut Dcb, profile: &SerialProfile) {
        dcb.length = u32::try_from(size_of::<Dcb>()).unwrap_or(0);
        dcb.baud_rate = profile.baud_rate;
        dcb.byte_size = profile.data_bits.as_u8();
        dcb.parity = match profile.parity {
            Parity::None => NOPARITY,
            Parity::Odd => ODDPARITY,
            Parity::Even => EVENPARITY,
        };
        dcb.stop_bits = match profile.stop_bits {
            StopBits::One => ONESTOPBIT,
            StopBits::Two => TWOSTOPBITS,
        };
        dcb.xon_char = 0x11;
        dcb.xoff_char = 0x13;

        let managed_mask = DCB_F_BINARY
            | DCB_F_PARITY
            | DCB_F_OUTX_CTS_FLOW
            | DCB_F_OUTX_DSR_FLOW
            | DCB_DTR_CONTROL_MASK
            | DCB_F_DSR_SENSITIVITY
            | DCB_F_OUTX
            | DCB_F_INX
            | DCB_F_ERROR_CHAR
            | DCB_F_NULL
            | DCB_RTS_CONTROL_MASK
            | DCB_F_ABORT_ON_ERROR;
        dcb.flags &= !managed_mask;
        dcb.flags |= DCB_F_BINARY;

        if profile.parity != Parity::None {
            dcb.flags |= DCB_F_PARITY;
        }
        if profile.dtr_on_open {
            dcb.flags |= DCB_DTR_CONTROL_ENABLE;
        }
        match profile.flow_control {
            FlowControl::None => {
                if profile.rts_on_open {
                    dcb.flags |= DCB_RTS_CONTROL_ENABLE;
                }
            }
            FlowControl::Hardware => {
                dcb.flags |= DCB_F_OUTX_CTS_FLOW | DCB_RTS_CONTROL_HANDSHAKE;
            }
            FlowControl::Software => {
                dcb.flags |= DCB_F_OUTX | DCB_F_INX;
                if profile.rts_on_open {
                    dcb.flags |= DCB_RTS_CONTROL_ENABLE;
                }
            }
        }
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    pub struct PlatformSerialPort {
        handle: Handle,
        read_event: Handle,
        write_event: Handle,
        stop_event: Handle,
    }

    // SAFETY: Win32 overlapped file/event handles may be transferred across threads.
    unsafe impl Send for PlatformSerialPort {}
    // SAFETY: Concurrent access is partitioned: reader exclusively uses `read_event`, writer
    // exclusively uses `write_event`, `stop_event` is set once on close, and Win32 handles allow
    // concurrent overlapped I/O and signaling.
    unsafe impl Sync for PlatformSerialPort {}

    impl PlatformSerialPort {
        pub fn open(profile: &SerialProfile) -> io::Result<Self> {
            let device_path = format_windows_device_path(&profile.port);
            let wide_path = to_wide_null(&device_path);

            // SAFETY: Valid null-terminated UTF-16 path passed to CreateFileW.
            let handle = unsafe {
                CreateFileW(
                    wide_path.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    ptr::null_mut(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED,
                    ptr::null_mut(),
                )
            };
            if handle == INVALID_HANDLE_VALUE || handle.is_null() {
                return Err(io::Error::last_os_error());
            }

            // SAFETY: Creates an unnamed manual-reset Win32 event with default security attributes.
            let read_event = unsafe { CreateEventW(ptr::null_mut(), 1, 0, ptr::null()) };
            // SAFETY: Creates an unnamed manual-reset Win32 event with default security attributes.
            let write_event = unsafe { CreateEventW(ptr::null_mut(), 1, 0, ptr::null()) };
            // SAFETY: Creates an unnamed manual-reset Win32 event with default security attributes.
            let stop_event = unsafe { CreateEventW(ptr::null_mut(), 1, 0, ptr::null()) };

            if read_event.is_null() || write_event.is_null() || stop_event.is_null() {
                let err = io::Error::last_os_error();
                // SAFETY: Closes only valid non-null Win32 handles created above before returning the error.
                unsafe {
                    if !read_event.is_null() {
                        CloseHandle(read_event);
                    }
                    if !write_event.is_null() {
                        CloseHandle(write_event);
                    }
                    if !stop_event.is_null() {
                        CloseHandle(stop_event);
                    }
                    CloseHandle(handle);
                }
                return Err(err);
            }

            let port = Self {
                handle,
                read_event,
                write_event,
                stop_event,
            };

            // SAFETY: `Dcb` is a `#[repr(C)]` POD Win32 struct valid in its all-zero bit pattern.
            let mut dcb: Dcb = unsafe { std::mem::zeroed() };
            dcb.length = u32::try_from(size_of::<Dcb>()).unwrap_or(0);
            // SAFETY: `port.handle` is a valid open serial handle and `dcb` has its byte length set.
            let got_state = unsafe { GetCommState(port.handle, &raw mut dcb) };
            if got_state == 0 {
                return Err(io::Error::last_os_error());
            }
            configure_dcb(&mut dcb, profile);
            // SAFETY: `port.handle` is valid and `dcb` holds initialized Win32 serial parameters.
            let set_state = unsafe { SetCommState(port.handle, &raw const dcb) };
            if set_state == 0 {
                return Err(io::Error::last_os_error());
            }

            // SAFETY: `port.handle` is a valid open Win32 serial handle.
            let _ = unsafe { SetupComm(port.handle, 16 * 1024, 16 * 1024) };

            // Golden Win32 serial read timeout: returns immediately if bytes are buffered,
            // else waits up to 50ms for the first byte and returns immediately upon arrival.
            let timeouts = CommTimeouts {
                read_interval_timeout: u32::MAX,
                read_total_timeout_multiplier: u32::MAX,
                read_total_timeout_constant: 50,
                write_total_timeout_multiplier: 0,
                write_total_timeout_constant: 2_000,
            };
            // SAFETY: `port.handle` is valid and `timeouts` is a fully initialized `CommTimeouts`.
            let set_timeouts = unsafe { SetCommTimeouts(port.handle, &raw const timeouts) };
            if set_timeouts == 0 {
                return Err(io::Error::last_os_error());
            }

            // SAFETY: `port.handle` is a valid open Win32 serial handle.
            let _ = unsafe {
                PurgeComm(
                    port.handle,
                    PURGE_RXCLEAR | PURGE_TXCLEAR | PURGE_RXABORT | PURGE_TXABORT,
                )
            };

            // Explicitly synchronize initial DTR/RTS lines (unless hardware RTS/CTS owns RTS).
            let _ = port.set_dtr(profile.dtr_on_open);
            if profile.flow_control != FlowControl::Hardware {
                let _ = port.set_rts(profile.rts_on_open);
            }

            Ok(port)
        }

        pub fn read(&self, buf: &mut [u8], closed: &AtomicBool) -> io::Result<usize> {
            if buf.is_empty() {
                return Ok(0);
            }
            let max_len = u32::try_from(buf.len()).unwrap_or(u32::MAX);

            loop {
                if closed.load(Ordering::Acquire) {
                    return Ok(0);
                }

                // SAFETY: `self.read_event` is a valid manual-reset Win32 event owned by `self`.
                unsafe {
                    ResetEvent(self.read_event);
                }
                let mut ov = Overlapped::with_event(self.read_event);
                let mut bytes_read: u32 = 0;

                // SAFETY: `self.handle` is valid, `buf` is exclusively borrowed for `max_len` bytes,
                // and `ov`/`bytes_read` remain alive until completion or synchronous cancellation.
                let ok = unsafe {
                    ReadFile(
                        self.handle,
                        buf.as_mut_ptr().cast::<c_void>(),
                        max_len,
                        &raw mut bytes_read,
                        &raw mut ov,
                    )
                };

                if ok != 0 {
                    if bytes_read > 0 {
                        return Ok(bytes_read as usize);
                    }
                    continue;
                }

                let err = io::Error::last_os_error();
                if err.raw_os_error() == Some(ERROR_IO_PENDING) {
                    let handles = [self.read_event, self.stop_event];
                    // SAFETY: `handles` holds 2 valid Win32 event handles alive for the wait duration.
                    let wait = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) };
                    if wait == WAIT_OBJECT_1 || closed.load(Ordering::Acquire) {
                        // SAFETY: Cancels the pending overlapped read and waits (`b_wait = 1`) so
                        // the kernel stops referencing `buf` and `ov` before this frame returns.
                        unsafe {
                            CancelIoEx(self.handle, &raw const ov);
                            let mut ignored = 0u32;
                            let _ = GetOverlappedResult(
                                self.handle,
                                &raw const ov,
                                &raw mut ignored,
                                1,
                            );
                        }
                        return Ok(0);
                    }
                    if wait == WAIT_OBJECT_0 {
                        let mut transferred = 0u32;
                        // SAFETY: `self.handle` is valid and `self.read_event` signaled `ov` completion.
                        let got_res = unsafe {
                            GetOverlappedResult(self.handle, &raw const ov, &raw mut transferred, 0)
                        };
                        if got_res != 0 {
                            if transferred > 0 {
                                return Ok(transferred as usize);
                            }
                            continue;
                        }
                        let ov_err = io::Error::last_os_error();
                        if ov_err.raw_os_error() == Some(ERROR_OPERATION_ABORTED) {
                            return Ok(0);
                        }
                        return Err(ov_err);
                    }
                    return Err(io::Error::last_os_error());
                }

                if err.raw_os_error() == Some(ERROR_OPERATION_ABORTED) {
                    return Ok(0);
                }
                return Err(err);
            }
        }

        pub fn write_all(&self, data: &[u8]) -> io::Result<()> {
            let mut offset = 0;
            while offset < data.len() {
                let slice = &data[offset..];
                let to_write = u32::try_from(slice.len()).unwrap_or(u32::MAX);
                // SAFETY: `self.write_event` is a valid manual-reset Win32 event owned by `self`.
                unsafe {
                    ResetEvent(self.write_event);
                }
                let mut ov = Overlapped::with_event(self.write_event);
                let mut written: u32 = 0;

                // SAFETY: `self.handle` is valid, `slice` stays alive for `to_write` bytes, and
                // `ov`/`written` remain alive until completion or synchronous cancellation.
                let ok = unsafe {
                    WriteFile(
                        self.handle,
                        slice.as_ptr().cast::<c_void>(),
                        to_write,
                        &raw mut written,
                        &raw mut ov,
                    )
                };

                let transferred = if ok != 0 {
                    written as usize
                } else {
                    let err = io::Error::last_os_error();
                    if err.raw_os_error() != Some(ERROR_IO_PENDING) {
                        return Err(err);
                    }
                    // SAFETY: `self.write_event` is a valid Win32 event handle owned by `self`.
                    let wait = unsafe { WaitForSingleObject(self.write_event, 2_500) };
                    if wait != WAIT_OBJECT_0 {
                        // SAFETY: Cancels the timed-out overlapped write and waits (`b_wait = 1`)
                        // until the kernel releases `slice` and `ov` before returning.
                        unsafe {
                            CancelIoEx(self.handle, &raw const ov);
                            let mut ignored = 0u32;
                            let _ = GetOverlappedResult(
                                self.handle,
                                &raw const ov,
                                &raw mut ignored,
                                1,
                            );
                        }
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "serial write timed out",
                        ));
                    }
                    let mut tr = 0u32;
                    // SAFETY: `self.handle` is valid and `self.write_event` signaled `ov` completion.
                    let got_res =
                        unsafe { GetOverlappedResult(self.handle, &raw const ov, &raw mut tr, 0) };
                    if got_res == 0 {
                        return Err(io::Error::last_os_error());
                    }
                    tr as usize
                };

                if transferred == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::WriteZero,
                        "serial write transferred 0 bytes",
                    ));
                }
                offset += transferred;
            }
            Ok(())
        }

        pub fn set_dtr(&self, level: bool) -> io::Result<()> {
            let func = if level { SETDTR } else { CLRDTR };
            // SAFETY: `self.handle` is a valid open Win32 serial handle and `func` is `SETDTR`/`CLRDTR`.
            let ok = unsafe { EscapeCommFunction(self.handle, func) };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }

        pub fn set_rts(&self, level: bool) -> io::Result<()> {
            let func = if level { SETRTS } else { CLRRTS };
            // SAFETY: `self.handle` is a valid open Win32 serial handle and `func` is `SETRTS`/`CLRRTS`.
            let ok = unsafe { EscapeCommFunction(self.handle, func) };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }

        pub fn send_break(&self) -> io::Result<()> {
            // SAFETY: `self.handle` is a valid open Win32 serial device handle.
            let set_ok = unsafe { SetCommBreak(self.handle) };
            if set_ok == 0 {
                return Err(io::Error::last_os_error());
            }
            std::thread::sleep(Duration::from_millis(250));
            // SAFETY: `self.handle` is a valid open Win32 serial device handle.
            let clear_ok = unsafe { ClearCommBreak(self.handle) };
            if clear_ok == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }

        pub fn signal_close(&self) {
            // SAFETY: `self.stop_event` and `self.handle` remain valid until `Drop` runs.
            unsafe {
                SetEvent(self.stop_event);
                CancelIoEx(self.handle, ptr::null());
            }
        }
    }

    impl Drop for PlatformSerialPort {
        fn drop(&mut self) {
            // SAFETY: `Drop` has exclusive `&mut self`; wake waiters, cancel pending I/O, and
            // close every owned Win32 kernel handle exactly once.
            unsafe {
                SetEvent(self.stop_event);
                CancelIoEx(self.handle, ptr::null());
                CloseHandle(self.read_event);
                CloseHandle(self.write_event);
                CloseHandle(self.stop_event);
                CloseHandle(self.handle);
            }
        }
    }

    pub fn discover_serial_ports() -> Vec<DiscoveredSerialPort> {
        let mut by_port: BTreeMap<String, Option<String>> = BTreeMap::new();

        // 1. Primary source: HKLM\HARDWARE\DEVICEMAP\SERIALCOMM (maps driver name -> COMn)
        enumerate_registry_serialcomm(&mut by_port);

        // 2. Supplement: QueryDosDeviceW for virtual/bridged COM ports not listed in SERIALCOMM
        enumerate_dos_com_devices(&mut by_port);

        let mut ports: Vec<DiscoveredSerialPort> = by_port
            .into_iter()
            .map(|(port, description)| DiscoveredSerialPort { port, description })
            .collect();
        ports.sort_by_key(|a| port_sort_key(&a.port));
        ports
    }

    fn enumerate_registry_serialcomm(out: &mut BTreeMap<String, Option<String>>) {
        let subkey = to_wide_null("HARDWARE\\DEVICEMAP\\SERIALCOMM");
        let mut hkey: Hkey = ptr::null_mut();
        // SAFETY: `subkey` is null-terminated UTF-16 and `hkey` is a valid out-pointer.
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                subkey.as_ptr(),
                0,
                KEY_READ,
                &raw mut hkey,
            )
        };
        if status != 0 || hkey.is_null() {
            return;
        }

        let mut index = 0u32;
        let mut name_buf = vec![0u16; 256];
        let mut data_buf = vec![0u8; 256];
        loop {
            let mut name_len = u32::try_from(name_buf.len()).unwrap_or(u32::MAX);
            let mut data_len = u32::try_from(data_buf.len()).unwrap_or(u32::MAX);
            let mut value_type = 0u32;

            // SAFETY: `hkey` is an open registry key; `name_buf` and `data_buf` capacities match
            // `name_len` (UTF-16 units) and `data_len` (bytes).
            let res = unsafe {
                RegEnumValueW(
                    hkey,
                    index,
                    name_buf.as_mut_ptr(),
                    &raw mut name_len,
                    ptr::null_mut(),
                    &raw mut value_type,
                    data_buf.as_mut_ptr(),
                    &raw mut data_len,
                )
            };
            if res == ERROR_NO_MORE_ITEMS {
                break;
            }
            if res != 0 {
                break;
            }
            index = index.saturating_add(1);

            if value_type != REG_SZ || data_len < 2 {
                continue;
            }
            let driver_name = OsString::from_wide(&name_buf[..name_len as usize])
                .to_string_lossy()
                .trim()
                .to_string();

            let u16_count = (data_len as usize) / 2;
            let mut wide_val = Vec::with_capacity(u16_count);
            for &chunk in data_buf[..u16_count * 2].as_chunks::<2>().0 {
                let code = u16::from_le_bytes(chunk);
                if code == 0 {
                    break;
                }
                wide_val.push(code);
            }
            let port_name = OsString::from_wide(&wide_val)
                .to_string_lossy()
                .trim()
                .to_ascii_uppercase();
            if !port_name.is_empty() {
                let desc = driver_name
                    .rsplit('\\')
                    .next()
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                out.insert(port_name, desc);
            }
        }

        // SAFETY: `hkey` was opened by `RegOpenKeyExW` above and is closed once here.
        unsafe {
            RegCloseKey(hkey);
        }
    }

    fn enumerate_dos_com_devices(out: &mut BTreeMap<String, Option<String>>) {
        let mut capacity = 32 * 1024usize;
        let mut buf: Vec<u16>;
        let written = loop {
            buf = vec![0u16; capacity];
            let cap_u32 = u32::try_from(capacity).unwrap_or(u32::MAX);
            // SAFETY: Null device name enumerates MS-DOS device names into `buf` of `cap_u32` UTF-16 units.
            let res = unsafe { QueryDosDeviceW(ptr::null(), buf.as_mut_ptr(), cap_u32) };
            if res != 0 {
                break res as usize;
            }
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(ERROR_INSUFFICIENT_BUFFER) && capacity < 1024 * 1024 {
                capacity *= 2;
                continue;
            }
            return;
        };

        let slice = &buf[..written.min(buf.len())];
        for entry in slice.split(|&ch| ch == 0) {
            if entry.is_empty() {
                continue;
            }
            let name = OsString::from_wide(entry).to_string_lossy().into_owned();
            if is_windows_com_name(&name) {
                out.entry(name.to_ascii_uppercase()).or_insert(None);
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn win32_dcb_struct_matches_abi_size_and_bitfields() {
            use crate::config::DataBits;
            assert_eq!(size_of::<Dcb>(), 28);
            assert_eq!(size_of::<CommTimeouts>(), 20);

            let mut profile = SerialProfile::new("COM3", 115_200);
            profile.data_bits = DataBits::Seven;
            profile.parity = Parity::Even;
            profile.stop_bits = StopBits::Two;
            profile.flow_control = FlowControl::Hardware;
            profile.dtr_on_open = true;

            // SAFETY: `Dcb` is a `#[repr(C)]` POD Win32 struct valid in its all-zero representation.
            let mut dcb: Dcb = unsafe { std::mem::zeroed() };
            configure_dcb(&mut dcb, &profile);

            assert_eq!(dcb.length, 28);
            assert_eq!(dcb.baud_rate, 115_200);
            assert_eq!(dcb.byte_size, 7);
            assert_eq!(dcb.parity, EVENPARITY);
            assert_eq!(dcb.stop_bits, TWOSTOPBITS);
            assert_ne!(dcb.flags & DCB_F_BINARY, 0);
            assert_ne!(dcb.flags & DCB_F_PARITY, 0);
            assert_ne!(dcb.flags & DCB_F_OUTX_CTS_FLOW, 0);
            assert_eq!(dcb.flags & DCB_RTS_CONTROL_MASK, DCB_RTS_CONTROL_HANDSHAKE);
            assert_eq!(dcb.flags & DCB_DTR_CONTROL_MASK, DCB_DTR_CONTROL_ENABLE);

            profile.flow_control = FlowControl::Software;
            profile.parity = Parity::None;
            profile.dtr_on_open = false;
            configure_dcb(&mut dcb, &profile);
            assert_eq!(dcb.flags & DCB_F_PARITY, 0);
            assert_eq!(dcb.flags & DCB_F_OUTX_CTS_FLOW, 0);
            assert_ne!(dcb.flags & DCB_F_OUTX, 0);
            assert_ne!(dcb.flags & DCB_F_INX, 0);
            assert_eq!(dcb.flags & DCB_DTR_CONTROL_MASK, 0);
        }
    }
}

#[cfg(unix)]
mod platform {
    use super::port_sort_key;
    use crate::config::{
        DataBits, DiscoveredSerialPort, FlowControl, Parity, SerialProfile, StopBits,
    };
    use std::ffi::{CString, c_int, c_ulong, c_void};
    use std::fs;
    use std::io;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[cfg(target_os = "macos")]
    mod abi {
        pub type TcFlag = usize;
        pub type Speed = usize;
        pub type Nfds = std::ffi::c_uint;
        pub const NCCS: usize = 20;

        #[repr(C)]
        #[derive(Clone, Copy)]
        #[allow(
            clippy::struct_field_names,
            reason = "field names match the POSIX/macOS C struct termios ABI (`c_*`)"
        )]
        pub struct Termios {
            pub c_iflag: TcFlag,
            pub c_oflag: TcFlag,
            pub c_cflag: TcFlag,
            pub c_lflag: TcFlag,
            pub c_cc: [u8; NCCS],
            pub c_ispeed: Speed,
            pub c_ospeed: Speed,
        }

        pub const O_RDWR: i32 = 0x0002;
        pub const O_NOCTTY: i32 = 0x2_0000;
        pub const O_NONBLOCK: i32 = 0x0004;
        pub const TCSANOW: i32 = 0;
        pub const TCIOFLUSH: i32 = 3;

        pub const CSIZE: TcFlag = 0x0300;
        pub const CS5: TcFlag = 0x0000;
        pub const CS6: TcFlag = 0x0100;
        pub const CS7: TcFlag = 0x0200;
        pub const CS8: TcFlag = 0x0300;
        pub const CSTOPB: TcFlag = 0x0400;
        pub const CREAD: TcFlag = 0x0800;
        pub const PARENB: TcFlag = 0x1000;
        pub const PARODD: TcFlag = 0x2000;
        pub const CLOCAL: TcFlag = 0x8000;
        pub const CRTSCTS: TcFlag = 0x0003_0000;

        pub const IXON: TcFlag = 0x0200;
        pub const IXOFF: TcFlag = 0x0400;
        pub const IXANY: TcFlag = 0x0800;

        pub const VMIN: usize = 16;
        pub const VTIME: usize = 17;

        pub const TIOCMGET: std::ffi::c_ulong = 0x4004_746a;
        pub const TIOCMSET: std::ffi::c_ulong = 0x8004_746d;
        pub const TIOCM_DTR: i32 = 0x0002;
        pub const TIOCM_RTS: i32 = 0x0004;
        pub const IOSSIOSPEED: std::ffi::c_ulong = 0x8008_5402;

        pub fn standard_speed(baud: u32) -> Option<Speed> {
            match baud {
                9_600 | 19_200 | 38_400 | 57_600 | 115_200 | 230_400 => Some(baud as Speed),
                _ => None,
            }
        }
    }

    #[cfg(not(target_os = "macos"))]
    mod abi {
        pub type TcFlag = u32;
        pub type Speed = u32;
        pub type Nfds = std::ffi::c_ulong;
        pub const NCCS: usize = 32;

        #[repr(C)]
        #[derive(Clone, Copy)]
        #[allow(
            clippy::struct_field_names,
            reason = "field names match the POSIX/Linux C struct termios ABI (`c_*`)"
        )]
        pub struct Termios {
            pub c_iflag: TcFlag,
            pub c_oflag: TcFlag,
            pub c_cflag: TcFlag,
            pub c_lflag: TcFlag,
            pub c_line: u8,
            pub c_cc: [u8; NCCS],
            pub c_ispeed: Speed,
            pub c_ospeed: Speed,
        }

        pub const O_RDWR: i32 = 0x0002;
        pub const O_NOCTTY: i32 = 0x0100;
        pub const O_NONBLOCK: i32 = 0x0800;
        pub const TCSANOW: i32 = 0;
        pub const TCIOFLUSH: i32 = 2;

        pub const CSIZE: TcFlag = 0o000_060;
        pub const CS5: TcFlag = 0o000_000;
        pub const CS6: TcFlag = 0o000_020;
        pub const CS7: TcFlag = 0o000_040;
        pub const CS8: TcFlag = 0o000_060;
        pub const CSTOPB: TcFlag = 0o000_100;
        pub const CREAD: TcFlag = 0o000_200;
        pub const PARENB: TcFlag = 0o000_400;
        pub const PARODD: TcFlag = 0o001_000;
        pub const CLOCAL: TcFlag = 0o004_000;
        pub const CRTSCTS: TcFlag = 0x8000_0000;

        pub const IXON: TcFlag = 0o002_000;
        pub const IXANY: TcFlag = 0o004_000;
        pub const IXOFF: TcFlag = 0o010_000;

        pub const VMIN: usize = 6;
        pub const VTIME: usize = 5;

        pub const TIOCMGET: std::ffi::c_ulong = 0x5415;
        pub const TIOCMSET: std::ffi::c_ulong = 0x5418;
        pub const TIOCM_DTR: i32 = 0x002;
        pub const TIOCM_RTS: i32 = 0x004;

        pub fn standard_speed(baud: u32) -> Option<Speed> {
            match baud {
                9_600 => Some(0o000_015),
                19_200 => Some(0o000_016),
                38_400 => Some(0o000_017),
                57_600 => Some(0o010_001),
                115_200 => Some(0o010_002),
                230_400 => Some(0o010_003),
                460_800 => Some(0o010_004),
                921_600 => Some(0o010_007),
                _ => None,
            }
        }
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct PollFd {
        fd: c_int,
        events: i16,
        revents: i16,
    }

    const POLLIN: i16 = 0x0001;
    const POLLERR: i16 = 0x0008;
    const POLLHUP: i16 = 0x0010;
    const POLLNVAL: i16 = 0x0020;

    unsafe extern "C" {
        fn open(path: *const std::ffi::c_char, oflag: c_int, ...) -> c_int;
        fn close(fd: c_int) -> c_int;
        fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
        fn write(fd: c_int, buf: *const c_void, count: usize) -> isize;
        fn pipe(fds: *mut c_int) -> c_int;
        fn poll(fds: *mut PollFd, nfds: abi::Nfds, timeout: c_int) -> c_int;
        fn tcgetattr(fd: c_int, termios_p: *mut abi::Termios) -> c_int;
        fn tcsetattr(fd: c_int, optional_actions: c_int, termios_p: *const abi::Termios) -> c_int;
        fn tcflush(fd: c_int, queue_selector: c_int) -> c_int;
        fn tcsendbreak(fd: c_int, duration: c_int) -> c_int;
        fn cfsetispeed(termios_p: *mut abi::Termios, speed: abi::Speed) -> c_int;
        fn cfsetospeed(termios_p: *mut abi::Termios, speed: abi::Speed) -> c_int;
        fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    }

    pub struct PlatformSerialPort {
        fd: c_int,
        wake_reader: c_int,
        wake_writer: c_int,
    }

    impl PlatformSerialPort {
        pub fn open(profile: &SerialProfile) -> io::Result<Self> {
            let c_path = CString::new(profile.port.trim()).map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidInput, "NUL byte in port path")
            })?;

            // SAFETY: `c_path` is a valid NUL-terminated C string; `open` flags request no mode arg.
            let fd = unsafe {
                open(
                    c_path.as_ptr(),
                    abi::O_RDWR | abi::O_NOCTTY | abi::O_NONBLOCK,
                )
            };
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }

            let mut pipe_fds: [c_int; 2] = [-1; 2];
            // SAFETY: `pipe_fds` is a valid writable 2-element `c_int` array.
            let pipe_res = unsafe { pipe(pipe_fds.as_mut_ptr()) };
            if pipe_res < 0 {
                let err = io::Error::last_os_error();
                // SAFETY: `fd` was opened above and is closed once on initialization failure.
                unsafe {
                    close(fd);
                }
                return Err(err);
            }

            let port = Self {
                fd,
                wake_reader: pipe_fds[0],
                wake_writer: pipe_fds[1],
            };

            // SAFETY: `abi::Termios` is a `#[repr(C)]` POD POSIX struct valid when zeroed.
            let mut tio: abi::Termios = unsafe { std::mem::zeroed() };
            // SAFETY: `port.fd` is an open serial descriptor and `tio` is a valid out-pointer.
            let get_res = unsafe { tcgetattr(port.fd, &raw mut tio) };
            if get_res < 0 {
                return Err(io::Error::last_os_error());
            }

            // Raw serial mode (disable canonical processing, echo, signals, output translation)
            tio.c_iflag = 0;
            tio.c_oflag = 0;
            tio.c_lflag = 0;
            tio.c_cflag &= !(abi::CSIZE | abi::PARENB | abi::PARODD | abi::CSTOPB | abi::CRTSCTS);
            tio.c_cflag |= abi::CREAD | abi::CLOCAL;
            tio.c_cflag |= match profile.data_bits {
                DataBits::Five => abi::CS5,
                DataBits::Six => abi::CS6,
                DataBits::Seven => abi::CS7,
                DataBits::Eight => abi::CS8,
            };
            match profile.parity {
                Parity::None => {}
                Parity::Even => tio.c_cflag |= abi::PARENB,
                Parity::Odd => tio.c_cflag |= abi::PARENB | abi::PARODD,
            }
            if profile.stop_bits == StopBits::Two {
                tio.c_cflag |= abi::CSTOPB;
            }
            match profile.flow_control {
                FlowControl::None => {}
                FlowControl::Hardware => tio.c_cflag |= abi::CRTSCTS,
                FlowControl::Software => tio.c_iflag |= abi::IXON | abi::IXOFF | abi::IXANY,
            }
            tio.c_cc[abi::VMIN] = 1;
            tio.c_cc[abi::VTIME] = 0;

            let speed = abi::standard_speed(profile.baud_rate);
            if let Some(std_speed) = speed {
                // SAFETY: `tio` is a valid initialized `Termios` struct and `std_speed` is a valid ABI baud constant.
                unsafe {
                    cfsetispeed(&raw mut tio, std_speed);
                    cfsetospeed(&raw mut tio, std_speed);
                }
            }

            // SAFETY: `port.fd` is an open serial descriptor and `tio` is a fully initialized `Termios`.
            let set_res = unsafe { tcsetattr(port.fd, abi::TCSANOW, &raw const tio) };
            if set_res < 0 {
                return Err(io::Error::last_os_error());
            }

            if speed.is_none() {
                #[cfg(target_os = "macos")]
                {
                    let custom: abi::Speed = profile.baud_rate as abi::Speed;
                    // SAFETY: `port.fd` is open and `IOSSIOSPEED` expects a pointer to `abi::Speed`.
                    let ioctl_res = unsafe { ioctl(port.fd, abi::IOSSIOSPEED, &raw const custom) };
                    if ioctl_res < 0 {
                        return Err(io::Error::last_os_error());
                    }
                }
                #[cfg(not(target_os = "macos"))]
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!(
                            "custom baud rate {} is not in standard POSIX termios table on this target",
                            profile.baud_rate
                        ),
                    ));
                }
            }

            // SAFETY: `port.fd` is an open serial descriptor and `TCIOFLUSH` is a valid queue selector.
            let _ = unsafe { tcflush(port.fd, abi::TCIOFLUSH) };
            let _ = port.set_dtr(profile.dtr_on_open);
            if profile.flow_control != FlowControl::Hardware {
                let _ = port.set_rts(profile.rts_on_open);
            }

            Ok(port)
        }

        pub fn read(&self, buf: &mut [u8], closed: &AtomicBool) -> io::Result<usize> {
            if buf.is_empty() {
                return Ok(0);
            }
            loop {
                if closed.load(Ordering::Acquire) {
                    return Ok(0);
                }
                let mut fds = [
                    PollFd {
                        fd: self.fd,
                        events: POLLIN,
                        revents: 0,
                    },
                    PollFd {
                        fd: self.wake_reader,
                        events: POLLIN,
                        revents: 0,
                    },
                ];
                // SAFETY: `fds` is a valid writable 2-element `PollFd` array referencing open descriptors.
                let ready = unsafe { poll(fds.as_mut_ptr(), 2, 250) };
                if ready < 0 {
                    let err = io::Error::last_os_error();
                    if err.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    return Err(err);
                }
                if ready == 0 {
                    continue;
                }
                if (fds[1].revents & (POLLIN | POLLHUP | POLLERR | POLLNVAL)) != 0
                    || closed.load(Ordering::Acquire)
                {
                    return Ok(0);
                }
                if (fds[0].revents & (POLLERR | POLLHUP | POLLNVAL)) != 0 {
                    return Ok(0);
                }
                if (fds[0].revents & POLLIN) != 0 {
                    // SAFETY: `self.fd` is an open descriptor and `buf` is valid for `buf.len()` writable bytes.
                    let n = unsafe { read(self.fd, buf.as_mut_ptr().cast::<c_void>(), buf.len()) };
                    if n > 0 {
                        return Ok(n.cast_unsigned());
                    }
                    if n == 0 {
                        return Ok(0);
                    }
                    let err = io::Error::last_os_error();
                    if matches!(
                        err.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                    ) {
                        continue;
                    }
                    return Err(err);
                }
            }
        }

        pub fn write_all(&self, data: &[u8]) -> io::Result<()> {
            let mut offset = 0;
            while offset < data.len() {
                let slice = &data[offset..];
                // SAFETY: `self.fd` is an open descriptor and `slice` is valid for `slice.len()` readable bytes.
                let n = unsafe { write(self.fd, slice.as_ptr().cast::<c_void>(), slice.len()) };
                if n > 0 {
                    offset += n.cast_unsigned();
                    continue;
                }
                if n == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::WriteZero,
                        "serial write returned 0 bytes",
                    ));
                }
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                if err.kind() == io::ErrorKind::WouldBlock {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                    continue;
                }
                return Err(err);
            }
            Ok(())
        }

        pub fn set_dtr(&self, level: bool) -> io::Result<()> {
            self.set_modem_bit(abi::TIOCM_DTR, level)
        }

        pub fn set_rts(&self, level: bool) -> io::Result<()> {
            self.set_modem_bit(abi::TIOCM_RTS, level)
        }

        fn set_modem_bit(&self, bit: c_int, level: bool) -> io::Result<()> {
            let mut status: c_int = 0;
            // SAFETY: `self.fd` is open and `TIOCMGET` writes modem status bits into `status`.
            let get_res = unsafe { ioctl(self.fd, abi::TIOCMGET, &raw mut status) };
            if get_res < 0 {
                return Err(io::Error::last_os_error());
            }
            if level {
                status |= bit;
            } else {
                status &= !bit;
            }
            // SAFETY: `self.fd` is open and `TIOCMSET` reads modem status bits from `status`.
            let set_res = unsafe { ioctl(self.fd, abi::TIOCMSET, &raw const status) };
            if set_res < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }

        pub fn send_break(&self) -> io::Result<()> {
            // SAFETY: `self.fd` is an open serial descriptor.
            let res = unsafe { tcsendbreak(self.fd, 0) };
            if res < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }

        pub fn signal_close(&self) {
            let byte: u8 = 1;
            // SAFETY: `self.wake_writer` is an open pipe write fd and `byte` is 1 readable byte.
            unsafe {
                let _ = write(self.wake_writer, (&raw const byte).cast::<c_void>(), 1);
            }
        }
    }

    impl Drop for PlatformSerialPort {
        fn drop(&mut self) {
            self.signal_close();
            // SAFETY: `Drop` has exclusive `&mut self`; close each owned file descriptor once.
            unsafe {
                close(self.wake_writer);
                close(self.wake_reader);
                close(self.fd);
            }
        }
    }

    pub fn discover_serial_ports() -> Vec<DiscoveredSerialPort> {
        let mut ports = Vec::new();
        let Ok(entries) = fs::read_dir("/dev") else {
            return ports;
        };

        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            #[cfg(target_os = "macos")]
            let matched = name.starts_with("cu.");
            #[cfg(not(target_os = "macos"))]
            let matched = name.starts_with("ttyUSB")
                || name.starts_with("ttyACM")
                || name.starts_with("ttyS")
                || name.starts_with("ttyAMA")
                || name.starts_with("rfcomm");

            if !matched {
                continue;
            }

            // On Linux, filter out non-hardware ghost /dev/ttyS* nodes without a backing sysfs device.
            #[cfg(target_os = "linux")]
            if name.starts_with("ttyS")
                && !std::path::Path::new(&format!("/sys/class/tty/{name}/device")).exists()
            {
                continue;
            }

            let desc = if name.starts_with("ttyUSB") || name.starts_with("cu.usbserial") {
                Some("USB Serial".to_string())
            } else if name.starts_with("ttyACM") || name.starts_with("cu.usbmodem") {
                Some("USB CDC ACM".to_string())
            } else {
                None
            };
            ports.push(DiscoveredSerialPort {
                port: format!("/dev/{name}"),
                description: desc,
            });
        }

        ports.sort_by_key(|a| port_sort_key(&a.port));
        ports
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_sort_key_orders_com_ports_numerically() {
        let mut names = vec!["COM10", "COM2", "COM1", "COM20", "COM3"];
        names.sort_by_key(|p| port_sort_key(p));
        assert_eq!(names, vec!["COM1", "COM2", "COM3", "COM10", "COM20"]);
    }

    #[test]
    fn discover_serial_ports_does_not_panic() {
        let _ports = discover_serial_ports();
    }
}
