//! Standalone panic crash report writer and lock-free, allocation-free native OS crash handler.
//!
//! Captures:
//! 1. Fatal Rust panics via [`write_panic_crash_report`] (standalone timestamped `.log` file
//!    with system metadata, thread info, payload, backtrace, and logger telemetry).
//! 2. Native OS crashes (Windows `SetUnhandledExceptionFilter` under `windows_subsystem = "windows"`,
//!    Unix `sigaction` for `SIGSEGV`/`SIGABRT`/`SIGBUS`/`SIGFPE`/`SIGILL`) into pre-encoded
//!    double-buffered static target paths using zero heap allocations and zero locks inside the
//!    crash handler.

use parking_lot::Mutex;
use pawsh_core::{
    CRASH_LOG_PREFIX, DEFAULT_MAX_CRASH_FILES, LogStatsSnapshot, active_log_file_path,
    format_utc_timestamp_compact, format_utc_timestamp_iso, prune_crash_files,
};
use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::SystemTime;

#[cfg(target_os = "windows")]
const MAX_PATH_CODE_UNITS: usize = 520;
#[cfg(unix)]
const MAX_PATH_BYTES: usize = 1024;
#[cfg(target_os = "windows")]
const MAX_NATIVE_FRAMES: usize = 48;

/// Structured metadata rendered into a standalone Rust panic crash report.
#[derive(Clone, Debug)]
pub struct PanicCrashReport<'a> {
    pub version: &'a str,
    pub profile: &'a str,
    pub os: &'a str,
    pub arch: &'a str,
    pub pid: u32,
    pub uptime_secs: u64,
    pub thread_name: &'a str,
    pub thread_id: &'a str,
    pub location: &'a str,
    pub payload: &'a str,
    pub backtrace: &'a str,
    pub active_log_file: &'a Path,
    pub stats: Option<LogStatsSnapshot>,
}

/// Formats a structured, greppable multi-section crash report for a fatal Rust panic.
pub fn format_panic_crash_report(report: &PanicCrashReport<'_>) -> String {
    let ts = format_utc_timestamp_iso(SystemTime::now());
    let mut out = String::with_capacity(1024 + report.backtrace.len());
    let _ = writeln!(out, "=== PAWSH PANIC CRASH REPORT ===");
    let _ = writeln!(out, "timestamp_utc : {ts}");
    let _ = writeln!(
        out,
        "version       : {} ({})",
        report.version, report.profile
    );
    let _ = writeln!(out, "platform      : {}/{}", report.os, report.arch);
    let _ = writeln!(out, "pid           : {}", report.pid);
    let _ = writeln!(out, "uptime_secs   : {}", report.uptime_secs);
    let _ = writeln!(
        out,
        "thread        : {} ({})",
        report.thread_name, report.thread_id
    );
    let _ = writeln!(out, "location      : {}", report.location);
    let _ = writeln!(out, "active_log    : {}", report.active_log_file.display());
    if let Some(stats) = report.stats {
        let _ = writeln!(
            out,
            "log_stats     : written={} bytes={} dropped={} write_errors={} rotations={}",
            stats.records_written,
            stats.bytes_written,
            stats.records_dropped,
            stats.write_errors,
            stats.rotations
        );
    }
    let _ = writeln!(out);
    let _ = writeln!(out, "--- PANIC PAYLOAD ---");
    let _ = writeln!(out, "{}", report.payload);
    let _ = writeln!(out);
    let _ = writeln!(out, "--- BACKTRACE ---");
    let _ = writeln!(out, "{}", report.backtrace.trim_end());
    let _ = writeln!(out, "=== END PANIC CRASH REPORT ===");
    out
}

/// Writes a standalone panic crash report file into `log_dir`, syncs it to disk, and prunes
/// older crash reports beyond [`DEFAULT_MAX_CRASH_FILES`].
pub fn write_panic_crash_report(
    log_dir: &Path,
    report: &PanicCrashReport<'_>,
) -> io::Result<PathBuf> {
    fs::create_dir_all(log_dir)?;
    let ts = format_utc_timestamp_compact(SystemTime::now());
    let path = log_dir.join(format!("{CRASH_LOG_PREFIX}{ts}-pid{}.log", report.pid));
    let body = format_panic_crash_report(report);
    let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
    file.write_all(body.as_bytes())?;
    file.flush()?;
    file.sync_all()?;
    prune_crash_files(log_dir, DEFAULT_MAX_CRASH_FILES);
    Ok(path)
}

/// Fixed-capacity stack buffer formatter for allocation-free, lock-free crash handlers.
#[derive(Clone)]
struct StackBuf<const N: usize> {
    buf: [u8; N],
    len: usize,
}

impl<const N: usize> StackBuf<N> {
    const fn new() -> Self {
        Self {
            buf: [0u8; N],
            len: 0,
        }
    }

    fn as_bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }

    fn push_bytes(&mut self, bytes: &[u8]) {
        let avail = N.saturating_sub(self.len);
        let copy_len = bytes.len().min(avail);
        if copy_len > 0 {
            self.buf[self.len..self.len + copy_len].copy_from_slice(&bytes[..copy_len]);
            self.len += copy_len;
        }
    }

    fn push_str(&mut self, s: &str) {
        self.push_bytes(s.as_bytes());
    }

    fn push_u64(&mut self, mut val: u64) {
        let mut tmp = [0u8; 20];
        let mut pos = tmp.len();
        if val == 0 {
            self.push_bytes(b"0");
            return;
        }
        while val > 0 {
            pos -= 1;
            tmp[pos] = b'0' + u8::try_from(val % 10).unwrap_or(0);
            val /= 10;
        }
        self.push_bytes(&tmp[pos..]);
    }

    fn push_hex_u64(&mut self, val: u64, width: usize) {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        self.push_bytes(b"0x");
        let mut tmp = [b'0'; 16];
        let mut v = val;
        let mut i = 16;
        while v > 0 && i > 0 {
            i -= 1;
            tmp[i] = HEX[(v & 0xF) as usize];
            v >>= 4;
        }
        let start = i.min(16usize.saturating_sub(width.min(16)));
        self.push_bytes(&tmp[start..]);
    }
}

/// Maps Windows NTSTATUS/exception codes to human-readable labels.
#[cfg_attr(
    not(any(target_os = "windows", test)),
    allow(
        dead_code,
        reason = "tested cross-platform and used by Windows crash handler"
    )
)]
pub const fn exception_code_name(code: u32) -> &'static str {
    match code {
        0xC000_0005 => "EXCEPTION_ACCESS_VIOLATION",
        0xC000_0006 => "EXCEPTION_IN_PAGE_ERROR",
        0xC000_001D => "EXCEPTION_ILLEGAL_INSTRUCTION",
        0xC000_0025 => "EXCEPTION_NONCONTINUABLE_EXCEPTION",
        0xC000_0026 => "EXCEPTION_INVALID_DISPOSITION",
        0xC000_008C => "EXCEPTION_ARRAY_BOUNDS_EXCEEDED",
        0xC000_008D => "EXCEPTION_FLT_DENORMAL_OPERAND",
        0xC000_008E => "EXCEPTION_FLT_DIVIDE_BY_ZERO",
        0xC000_008F => "EXCEPTION_FLT_INEXACT_RESULT",
        0xC000_0090 => "EXCEPTION_FLT_INVALID_OPERATION",
        0xC000_0091 => "EXCEPTION_FLT_OVERFLOW",
        0xC000_0092 => "EXCEPTION_FLT_STACK_CHECK",
        0xC000_0093 => "EXCEPTION_FLT_UNDERFLOW",
        0xC000_0094 => "EXCEPTION_INT_DIVIDE_BY_ZERO",
        0xC000_0095 => "EXCEPTION_INT_OVERFLOW",
        0xC000_0096 => "EXCEPTION_PRIV_INSTRUCTION",
        0xC000_00FD => "EXCEPTION_STACK_OVERFLOW",
        0xC000_0374 => "STATUS_HEAP_CORRUPTION",
        0xC000_0409 => "STATUS_STACK_BUFFER_OVERRUN",
        0x4000_0015 => "STATUS_FATAL_APP_EXIT",
        0x8000_0003 => "EXCEPTION_BREAKPOINT",
        _ => "UNKNOWN_EXCEPTION",
    }
}

/// Maps Unix fatal signal numbers to human-readable labels.
#[cfg_attr(
    not(any(unix, test)),
    allow(
        dead_code,
        reason = "tested cross-platform and used by Unix crash handler"
    )
)]
pub const fn signal_name(sig: i32) -> &'static str {
    #[cfg(unix)]
    {
        match sig {
            libc::SIGSEGV => "SIGSEGV",
            libc::SIGABRT => "SIGABRT",
            libc::SIGBUS => "SIGBUS",
            libc::SIGFPE => "SIGFPE",
            libc::SIGILL => "SIGILL",
            _ => "UNKNOWN_SIGNAL",
        }
    }
    #[cfg(not(unix))]
    {
        match sig {
            4 => "SIGILL",
            6 => "SIGABRT",
            7 => "SIGBUS",
            8 => "SIGFPE",
            11 => "SIGSEGV",
            _ => "UNKNOWN_SIGNAL",
        }
    }
}

// ---------------------------------------------------------------------------
// Double-buffered lock-free pre-encoded crash report target paths
// ---------------------------------------------------------------------------

#[cfg(target_os = "windows")]
#[derive(Clone, Copy)]
struct CrashPathSlot {
    crash_path: [u16; MAX_PATH_CODE_UNITS],
    crash_len: usize,
    daily_path: [u16; MAX_PATH_CODE_UNITS],
    daily_len: usize,
}

#[cfg(target_os = "windows")]
impl CrashPathSlot {
    const fn empty() -> Self {
        Self {
            crash_path: [0u16; MAX_PATH_CODE_UNITS],
            crash_len: 0,
            daily_path: [0u16; MAX_PATH_CODE_UNITS],
            daily_len: 0,
        }
    }

    fn encode_wide(dst: &mut [u16; MAX_PATH_CODE_UNITS], path: &Path) -> usize {
        use std::os::windows::ffi::OsStrExt;
        dst.fill(0);
        let mut idx = 0usize;
        for unit in path.as_os_str().encode_wide() {
            if idx + 1 >= MAX_PATH_CODE_UNITS {
                return 0;
            }
            dst[idx] = unit;
            idx += 1;
        }
        dst[idx] = 0;
        idx
    }
}

#[cfg(unix)]
#[derive(Clone, Copy)]
struct CrashPathSlot {
    crash_path: [u8; MAX_PATH_BYTES],
    crash_len: usize,
    daily_path: [u8; MAX_PATH_BYTES],
    daily_len: usize,
}

#[cfg(unix)]
impl CrashPathSlot {
    const fn empty() -> Self {
        Self {
            crash_path: [0u8; MAX_PATH_BYTES],
            crash_len: 0,
            daily_path: [0u8; MAX_PATH_BYTES],
            daily_len: 0,
        }
    }

    fn encode_cstr(dst: &mut [u8; MAX_PATH_BYTES], path: &Path) -> usize {
        use std::os::unix::ffi::OsStrExt;
        dst.fill(0);
        let bytes = path.as_os_str().as_bytes();
        if bytes.is_empty() || bytes.len() + 1 >= MAX_PATH_BYTES || bytes.contains(&0) {
            return 0;
        }
        dst[..bytes.len()].copy_from_slice(bytes);
        dst[bytes.len()] = 0;
        bytes.len()
    }
}

#[cfg(any(target_os = "windows", unix))]
static ACTIVE_PATH_SLOT: AtomicUsize = AtomicUsize::new(0);
#[cfg(any(target_os = "windows", unix))]
static PATH_UPDATE_LOCK: Mutex<()> = Mutex::new(());
#[cfg(any(target_os = "windows", unix))]
static mut CRASH_PATH_SLOTS: [CrashPathSlot; 2] = [CrashPathSlot::empty(), CrashPathSlot::empty()];

/// Updates the pre-encoded target paths used by the native crash handler without interrupting
/// concurrent reads. Safe to call after live log-directory changes.
pub fn update_native_crash_paths(log_dir: &Path, file_prefix: &str) {
    #[cfg(any(target_os = "windows", unix))]
    {
        let crash_path = log_dir.join(format!(
            "{CRASH_LOG_PREFIX}native-pid{}.log",
            std::process::id()
        ));
        let daily_path = active_log_file_path(log_dir, file_prefix);

        let _guard = PATH_UPDATE_LOCK.lock();
        let cur = ACTIVE_PATH_SLOT.load(Ordering::Relaxed);
        let next = cur ^ 1;
        let mut slot = CrashPathSlot::empty();

        #[cfg(target_os = "windows")]
        {
            slot.crash_len = CrashPathSlot::encode_wide(&mut slot.crash_path, &crash_path);
            slot.daily_len = CrashPathSlot::encode_wide(&mut slot.daily_path, &daily_path);
        }
        #[cfg(unix)]
        {
            slot.crash_len = CrashPathSlot::encode_cstr(&mut slot.crash_path, &crash_path);
            slot.daily_len = CrashPathSlot::encode_cstr(&mut slot.daily_path, &daily_path);
        }

        // SAFETY: `PATH_UPDATE_LOCK` serializes all writers and `next` is strictly the inactive
        // slot (not currently indexed by `ACTIVE_PATH_SLOT`). Publishing `next` with `Release`
        // ensures crash handlers loading with `Acquire` observe the fully initialized slot.
        unsafe {
            CRASH_PATH_SLOTS[next] = slot;
        }
        ACTIVE_PATH_SLOT.store(next, Ordering::Release);
    }

    #[cfg(not(any(target_os = "windows", unix)))]
    {
        let _ = (log_dir, file_prefix);
    }
}

/// Installs the OS-native crash handler and initializes its target report paths.
pub fn install_native_crash_handler(log_dir: &Path, file_prefix: &str) {
    update_native_crash_paths(log_dir, file_prefix);

    #[cfg(target_os = "windows")]
    {
        win32::install();
    }

    #[cfg(unix)]
    {
        unix::install();
    }
}

// ---------------------------------------------------------------------------
// Windows Unhandled Exception Filter (zero heap, zero locks)
// ---------------------------------------------------------------------------

#[cfg(target_os = "windows")]
mod win32 {
    use super::{
        ACTIVE_PATH_SLOT, CRASH_PATH_SLOTS, MAX_NATIVE_FRAMES, StackBuf, exception_code_name,
    };
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::atomic::{AtomicBool, Ordering};

    const EXCEPTION_CONTINUE_SEARCH: i32 = 0;
    const EXCEPTION_ACCESS_VIOLATION: u32 = 0xC000_0005;
    const FILE_APPEND_DATA: u32 = 0x0004;
    const FILE_SHARE_READ: u32 = 0x0001;
    const FILE_SHARE_WRITE: u32 = 0x0002;
    const OPEN_ALWAYS: u32 = 4;
    const FILE_ATTRIBUTE_NORMAL: u32 = 0x0080;
    const INVALID_HANDLE_VALUE: isize = -1;

    #[repr(C)]
    struct ExceptionRecord {
        code: u32,
        flags: u32,
        next_record: *mut Self,
        address: *mut c_void,
        number_parameters: u32,
        #[cfg(target_pointer_width = "64")]
        _pad: u32,
        information: [usize; 15],
    }

    #[repr(C)]
    struct ExceptionPointers {
        exception_record: *mut ExceptionRecord,
        context_record: *mut c_void,
    }

    type UnhandledExceptionFilterFn = unsafe extern "system" fn(*mut ExceptionPointers) -> i32;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetUnhandledExceptionFilter(
            filter: Option<UnhandledExceptionFilterFn>,
        ) -> Option<UnhandledExceptionFilterFn>;
        fn RtlCaptureStackBackTrace(
            frames_to_skip: u32,
            frames_to_capture: u32,
            backtrace: *mut *mut c_void,
            backtrace_hash: *mut u32,
        ) -> u16;
        fn GetCurrentProcessId() -> u32;
        fn GetCurrentThreadId() -> u32;
        fn CreateFileW(
            file_name: *const u16,
            desired_access: u32,
            share_mode: u32,
            security_attributes: *const c_void,
            creation_disposition: u32,
            flags_and_attributes: u32,
            template_file: isize,
        ) -> isize;
        fn WriteFile(
            file: isize,
            buffer: *const u8,
            bytes_to_write: u32,
            bytes_written: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
        fn FlushFileBuffers(file: isize) -> i32;
        fn CloseHandle(handle: isize) -> i32;
    }

    static NATIVE_CRASH_IN_PROGRESS: AtomicBool = AtomicBool::new(false);
    static INSTALLED: AtomicBool = AtomicBool::new(false);

    pub(super) fn install() {
        if INSTALLED.swap(true, Ordering::AcqRel) {
            return;
        }
        // SAFETY: `unhandled_exception_filter` has the exact `LPTOP_LEVEL_EXCEPTION_FILTER`
        // ABI and performs only stack-buffered raw kernel32 file I/O.
        unsafe {
            let _ = SetUnhandledExceptionFilter(Some(unhandled_exception_filter));
        }
    }

    /// # Safety
    /// `path_ptr` must be null or point to a valid NUL-terminated UTF-16 path string that
    /// remains readable for the duration of this call.
    unsafe fn append_bytes_wide(path_ptr: *const u16, data: &[u8]) {
        if path_ptr.is_null() || data.is_empty() {
            return;
        }
        // SAFETY: `path_ptr` points to a null-terminated UTF-16 buffer stored in static memory,
        // and `data` is a valid readable slice for the duration of `WriteFile`.
        unsafe {
            let handle = CreateFileW(
                path_ptr,
                FILE_APPEND_DATA,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                ptr::null(),
                OPEN_ALWAYS,
                FILE_ATTRIBUTE_NORMAL,
                0,
            );
            if handle == INVALID_HANDLE_VALUE || handle == 0 {
                return;
            }
            let len = u32::try_from(data.len()).unwrap_or(u32::MAX);
            let mut written: u32 = 0;
            let _ = WriteFile(
                handle,
                data.as_ptr(),
                len,
                &raw mut written,
                ptr::null_mut(),
            );
            let _ = FlushFileBuffers(handle);
            let _ = CloseHandle(handle);
        }
    }

    unsafe extern "system" fn unhandled_exception_filter(info: *mut ExceptionPointers) -> i32 {
        if NATIVE_CRASH_IN_PROGRESS.swap(true, Ordering::AcqRel) {
            return EXCEPTION_CONTINUE_SEARCH;
        }

        let mut msg = StackBuf::<4096>::new();
        msg.push_str("=== PAWSH NATIVE CRASH REPORT (WINDOWS SEH) ===\n");
        msg.push_str("version       : ");
        msg.push_str(env!("CARGO_PKG_VERSION"));
        if cfg!(debug_assertions) {
            msg.push_str(" (debug)\n");
        } else {
            msg.push_str(" (release)\n");
        }
        msg.push_str("platform      : windows/");
        msg.push_str(std::env::consts::ARCH);
        msg.push_str("\n");

        // SAFETY: `GetCurrentProcessId` and `GetCurrentThreadId` take no arguments and are safe
        // to invoke from an unhandled exception filter.
        let (pid, tid) = unsafe { (GetCurrentProcessId(), GetCurrentThreadId()) };
        msg.push_str("pid           : ");
        msg.push_u64(u64::from(pid));
        msg.push_str("\ntid           : ");
        msg.push_u64(u64::from(tid));
        msg.push_str("\n");

        if !info.is_null() {
            // SAFETY: OS passed a valid `EXCEPTION_POINTERS` struct to the filter.
            let rec = unsafe { (*info).exception_record };
            if !rec.is_null() {
                // SAFETY: `exception_record` is valid while the filter executes.
                let (code, flags, addr, num_params, params) = unsafe {
                    (
                        (*rec).code,
                        (*rec).flags,
                        (*rec).address as usize,
                        (*rec).number_parameters,
                        (*rec).information,
                    )
                };
                msg.push_str("exception     : ");
                msg.push_hex_u64(u64::from(code), 8);
                msg.push_str(" (");
                msg.push_str(exception_code_name(code));
                msg.push_str(")\nflags         : ");
                msg.push_hex_u64(u64::from(flags), 8);
                msg.push_str("\naddress       : ");
                msg.push_hex_u64(addr as u64, 16);
                msg.push_str("\n");

                if code == EXCEPTION_ACCESS_VIOLATION && num_params >= 2 {
                    let op = match params[0] {
                        0 => "read",
                        1 => "write",
                        8 => "dep_exec",
                        _ => "other",
                    };
                    msg.push_str("av_operation  : ");
                    msg.push_str(op);
                    msg.push_str("\nav_address    : ");
                    msg.push_hex_u64(params[1] as u64, 16);
                    msg.push_str("\n");
                }
            }
        }

        let mut frames: [*mut c_void; MAX_NATIVE_FRAMES] = [ptr::null_mut(); MAX_NATIVE_FRAMES];
        let max_frames = u32::try_from(MAX_NATIVE_FRAMES).unwrap_or(48);
        // SAFETY: `frames` is a valid writable stack array of length `MAX_NATIVE_FRAMES`.
        let captured = unsafe {
            RtlCaptureStackBackTrace(0, max_frames, frames.as_mut_ptr(), ptr::null_mut())
        };
        msg.push_str("--- BACKTRACE (");
        msg.push_u64(u64::from(captured));
        msg.push_str(" frames) ---\n");
        for &frame in frames.iter().take(usize::from(captured)) {
            msg.push_str("  ");
            msg.push_hex_u64(frame as usize as u64, 16);
            msg.push_str("\n");
        }
        msg.push_str("=== END NATIVE CRASH REPORT ===\n");

        let slot_idx = ACTIVE_PATH_SLOT.load(Ordering::Acquire);
        // SAFETY: `slot_idx` was published with `Release` after filling the slot; reading it
        // directly from static storage avoids locking and allocation.
        let slot = unsafe { CRASH_PATH_SLOTS[slot_idx] };
        let data = msg.as_bytes();
        // SAFETY: Both path buffers are null-terminated UTF-16 slices when `*_len > 0`.
        unsafe {
            if slot.crash_len > 0 {
                append_bytes_wide(slot.crash_path.as_ptr(), data);
            }
            if slot.daily_len > 0 {
                append_bytes_wide(slot.daily_path.as_ptr(), data);
            }
        }

        EXCEPTION_CONTINUE_SEARCH
    }
}

// ---------------------------------------------------------------------------
// Unix async-signal-safe crash handler (zero heap, zero locks)
// ---------------------------------------------------------------------------

#[cfg(unix)]
mod unix {
    use super::{ACTIVE_PATH_SLOT, CRASH_PATH_SLOTS, StackBuf, signal_name};
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, Ordering};

    static INSTALLED: AtomicBool = AtomicBool::new(false);
    static IN_HANDLER: AtomicBool = AtomicBool::new(false);

    pub(super) fn install() {
        if INSTALLED.swap(true, Ordering::AcqRel) {
            return;
        }
        let signals = [
            libc::SIGSEGV,
            libc::SIGABRT,
            libc::SIGBUS,
            libc::SIGFPE,
            libc::SIGILL,
        ];
        for sig in signals {
            // SAFETY: `libc::sigaction` is initialized with `SA_SIGINFO | SA_RESETHAND` and an
            // async-signal-safe handler matching the `extern "C" fn(i32, *mut siginfo_t, *mut c_void)`
            // ABI. `SA_RESETHAND` restores the default disposition before entry so re-raising
            // terminates cleanly with the original signal.
            unsafe {
                let mut sa: libc::sigaction = std::mem::zeroed();
                sa.sa_sigaction = crash_signal_handler as *const () as usize;
                sa.sa_flags = libc::SA_SIGINFO | libc::SA_RESETHAND;
                let _ = libc::sigemptyset(&raw mut sa.sa_mask);
                let _ = libc::sigaction(sig, &raw const sa, std::ptr::null_mut());
            }
        }
    }

    /// # Safety
    /// `path_ptr` must be null or point to a valid NUL-terminated C path string that remains
    /// readable for the duration of this async-signal-safe call.
    unsafe fn append_bytes_fd(path_ptr: *const libc::c_char, data: &[u8]) {
        if path_ptr.is_null() || data.is_empty() {
            return;
        }
        // SAFETY: `open`, `write`, and `close` are POSIX async-signal-safe, and `path_ptr`
        // points to a valid null-terminated C string in static storage.
        unsafe {
            let fd = libc::open(
                path_ptr,
                libc::O_WRONLY | libc::O_CREAT | libc::O_APPEND,
                libc::c_uint::from(0o600u16),
            );
            if fd < 0 {
                return;
            }
            let _ = libc::write(fd, data.as_ptr().cast::<c_void>(), data.len());
            let _ = libc::close(fd);
        }
    }

    unsafe extern "C" fn crash_signal_handler(
        sig: libc::c_int,
        info: *mut libc::siginfo_t,
        _ucontext: *mut c_void,
    ) {
        if !IN_HANDLER.swap(true, Ordering::AcqRel) {
            let mut msg = StackBuf::<2048>::new();
            msg.push_str("=== PAWSH NATIVE CRASH REPORT (UNIX SIGNAL) ===\n");
            msg.push_str("version       : ");
            msg.push_str(env!("CARGO_PKG_VERSION"));
            if cfg!(debug_assertions) {
                msg.push_str(" (debug)\n");
            } else {
                msg.push_str(" (release)\n");
            }
            msg.push_str("platform      : ");
            msg.push_str(std::env::consts::OS);
            msg.push_str("/");
            msg.push_str(std::env::consts::ARCH);
            msg.push_str("\npid           : ");
            // SAFETY: `getpid` is async-signal-safe.
            let pid = unsafe { libc::getpid() };
            msg.push_u64(u64::from(pid.cast_unsigned()));
            msg.push_str("\nsignal        : ");
            msg.push_u64(u64::from(sig.cast_unsigned()));
            msg.push_str(" (");
            msg.push_str(signal_name(sig));
            msg.push_str(")\n");
            if !info.is_null() {
                // SAFETY: Kernel guarantees `siginfo_t` pointer validity when `SA_SIGINFO` is set.
                let fault_addr = unsafe { extract_fault_addr(info) };
                msg.push_str("fault_address : ");
                msg.push_hex_u64(u64::try_from(fault_addr).unwrap_or(0), 16);
                msg.push_str("\n");
            }
            msg.push_str("=== END NATIVE CRASH REPORT ===\n");

            let slot_idx = ACTIVE_PATH_SLOT.load(Ordering::Acquire);
            // SAFETY: `slot_idx` was published with `Release` after filling the slot.
            let slot = unsafe { CRASH_PATH_SLOTS[slot_idx] };
            let data = msg.as_bytes();
            // SAFETY: Both path buffers are null-terminated C strings when `*_len > 0`.
            unsafe {
                if slot.crash_len > 0 {
                    append_bytes_fd(slot.crash_path.as_ptr().cast::<libc::c_char>(), data);
                }
                if slot.daily_len > 0 {
                    append_bytes_fd(slot.daily_path.as_ptr().cast::<libc::c_char>(), data);
                }
            }
        }

        // SAFETY: `SA_RESETHAND` restored default signal disposition, so re-raising produces
        // the standard process termination / core dump behavior.
        unsafe {
            let _ = libc::raise(sig);
        }
    }

    /// # Safety
    /// `info` must be a valid non-null `siginfo_t` pointer supplied by the kernel for an
    /// `SA_SIGINFO` signal handler invocation.
    unsafe fn extract_fault_addr(info: *mut libc::siginfo_t) -> usize {
        #[cfg(target_os = "linux")]
        {
            // SAFETY: Caller verified `info` is non-null from a `SA_SIGINFO` signal delivery.
            unsafe { (*info).si_addr() as usize }
        }
        #[cfg(any(
            target_os = "macos",
            target_os = "freebsd",
            target_os = "netbsd",
            target_os = "openbsd"
        ))]
        {
            // SAFETY: Caller verified `info` is non-null from a `SA_SIGINFO` signal delivery.
            unsafe { (*info).si_addr as usize }
        }
        #[cfg(not(any(
            target_os = "linux",
            target_os = "macos",
            target_os = "freebsd",
            target_os = "netbsd",
            target_os = "openbsd"
        )))]
        {
            let _ = info;
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stack_buf_formats_strings_decimals_and_hex_without_allocation() {
        let mut buf = StackBuf::<128>::new();
        buf.push_str("pid=");
        buf.push_u64(0);
        buf.push_str(" next=");
        buf.push_u64(42_019);
        buf.push_str(" code=");
        buf.push_hex_u64(0xC000_0005, 8);
        assert_eq!(
            std::str::from_utf8(buf.as_bytes()).unwrap(),
            "pid=0 next=42019 code=0xc0000005"
        );

        let mut tiny = StackBuf::<5>::new();
        tiny.push_str("abcdefgh");
        assert_eq!(tiny.as_bytes(), b"abcde");
    }

    #[test]
    fn exception_and_signal_names_cover_common_faults() {
        assert_eq!(
            exception_code_name(0xC000_0005),
            "EXCEPTION_ACCESS_VIOLATION"
        );
        assert_eq!(exception_code_name(0xC000_00FD), "EXCEPTION_STACK_OVERFLOW");
        assert_eq!(exception_code_name(0xC000_0374), "STATUS_HEAP_CORRUPTION");
        assert_eq!(exception_code_name(0xDEAD_BEEF), "UNKNOWN_EXCEPTION");
        assert_eq!(signal_name(11), "SIGSEGV");
        assert_eq!(signal_name(6), "SIGABRT");
        assert_eq!(signal_name(999), "UNKNOWN_SIGNAL");
    }

    #[test]
    fn format_and_write_panic_crash_report_creates_and_prunes_files() {
        let dir = std::env::temp_dir().join(format!("pawsh-crash-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let active_log = dir.join("pawsh.2026-12-25.log");

        let report = PanicCrashReport {
            version: "1.7.11",
            profile: "test",
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            pid: std::process::id(),
            uptime_secs: 12,
            thread_name: "main",
            thread_id: "ThreadId(1)",
            location: "src/main.rs:42:5",
            payload: "simulated crash payload",
            backtrace: "0: test_frame\n1: main_frame\n",
            active_log_file: &active_log,
            stats: Some(LogStatsSnapshot {
                records_written: 100,
                bytes_written: 4096,
                records_dropped: 1,
                write_errors: 0,
                rotations: 2,
            }),
        };

        let written_path = write_panic_crash_report(&dir, &report).unwrap();
        assert!(written_path.exists());
        let body = fs::read_to_string(&written_path).unwrap();
        assert!(body.contains("PAWSH PANIC CRASH REPORT"));
        assert!(body.contains("simulated crash payload"));
        assert!(body.contains("src/main.rs:42:5"));
        assert!(body.contains("0: test_frame"));
        assert!(body.contains("written=100"));

        update_native_crash_paths(&dir, "pawsh");
        let _ = fs::remove_dir_all(&dir);
    }
}
