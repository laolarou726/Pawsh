//! Cross-platform OS-level global hotkey manager for Quake drop-down visor mode.
//!
//! GPUI's built-in `KeyBinding` system only receives keystrokes while a Pawsh window is visible
//! and focused. Once a Quake visor hides (via toggle or `hide_on_blur`), only an OS-level global
//! shortcut (or `pawsh cli toggle-quake` on Wayland) can summon it back.
//!
//! Pure-Rust / direct OS ABI implementation with zero extra crate dependencies:
//! - **Windows**: lazy background Win32 thread using `RegisterHotKey` / `UnregisterHotKey` +
//!   blocking `GetMessageW` loop (0% idle CPU, zero thread created when Quake is disabled).
//! - **macOS**: Carbon `HIToolbox` `RegisterEventHotKey` + `InstallEventHandler` (works on
//!   Apple Silicon and Intel without Accessibility/Input Monitoring TCC prompts).
//! - **Linux X11**: lazy background thread dynamically loading `libX11.so.6` via `dlopen` and
//!   grabbing root-window keys across Lock/NumLock masks with `poll()` wakeup (zero link-time
//!   X11 dependency; safe no-op on pure Wayland where users bind `pawsh cli toggle-quake`).

use parking_lot::Mutex;
use pawsh_config::{KeybindingPlatform, KeybindingsConfig, QuakeSettings, normalize_chord};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::mpsc;

/// Canonical platform-independent key token supported by OS global hotkeys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GlobalHotkeyKey {
    Char(char),
    Function(u8), // 1..=24
    Space,
    Tab,
    Enter,
    Escape,
    Backspace,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Up,
    Down,
    Left,
    Right,
}

/// Parsed OS-level global hotkey specification.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ParsedGlobalHotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub cmd: bool,
    pub key: GlobalHotkeyKey,
}

impl ParsedGlobalHotkey {
    /// Returns `true` if at least one modifier key is held.
    #[inline]
    pub const fn has_modifier(self) -> bool {
        self.ctrl || self.alt || self.shift || self.cmd
    }
}

/// Resolves the single effective Quake toggle chord from `[window.quake]` and `[keybindings]`
/// overrides for `platform`.
///
/// Honors explicit `[keybindings]` overrides for `"core.toggle_quake_window"` (including
/// `Unbound`), falling back to `quake.hotkey` (clamped).
#[must_use]
pub fn effective_quake_hotkey(
    quake: &QuakeSettings,
    overrides: &KeybindingsConfig,
    platform: KeybindingPlatform,
) -> Option<String> {
    if let Some(ov) = overrides.get("core.toggle_quake_window") {
        let chords = ov.chords();
        return chords.first().map(|c| (*c).to_string());
    }
    let clamped = quake.clamped();
    let trimmed = clamped.hotkey.trim();
    if trimmed.is_empty() {
        return None;
    }
    let _ = platform;
    Some(trimmed.to_string())
}

/// Parses a Pawsh/GPUI shortcut chord string (e.g. `"ctrl-`"`, `"alt-space"`, `"cmd-shift-t"`,
/// `"f12"`) into a [`ParsedGlobalHotkey`] suitable for OS global registration.
///
/// Rejects bare non-function typing keys without modifiers (e.g. `"a"` or `"space"`) so a
/// misconfigured chord can never hijack normal typing system-wide.
#[must_use]
pub fn parse_global_hotkey(
    chord: &str,
    platform: KeybindingPlatform,
) -> Option<ParsedGlobalHotkey> {
    let normalized = normalize_chord(chord, platform)?;
    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut cmd = false;

    // `normalize_chord` emits `<mods>-<key>` with canonical lowercase tokens, e.g. `ctrl-shift--`
    // or `ctrl-`` or `f12`. Handle trailing `--` (the `-` key itself) before splitting.
    let norm_str = normalized.as_str();
    let (prefix, trailing_minus) = if norm_str == "-" {
        ("", true)
    } else if let Some(p) = norm_str.strip_suffix("--") {
        (p, true)
    } else {
        (norm_str, false)
    };

    let mut tokens: Vec<&str> = prefix.split('-').filter(|t| !t.is_empty()).collect();
    if trailing_minus {
        tokens.push("-");
    }
    if tokens.is_empty() {
        return None;
    }

    let key_tok = tokens.pop()?;
    for mod_tok in tokens {
        match mod_tok {
            "ctrl" => ctrl = true,
            "alt" => alt = true,
            "shift" => shift = true,
            "cmd" => cmd = true,
            // Ignore unsupported modifier tokens like `fn` by rejecting the chord so we do not
            // silently register a broader global grab than the user intended.
            _ => return None,
        }
    }

    let key = parse_key_token(key_tok)?;
    let parsed = ParsedGlobalHotkey {
        ctrl,
        alt,
        shift,
        cmd,
        key,
    };

    // Require at least one modifier unless it is a dedicated function key (F1-F24).
    if !parsed.has_modifier() && !matches!(parsed.key, GlobalHotkeyKey::Function(_)) {
        return None;
    }

    Some(parsed)
}

fn parse_key_token(tok: &str) -> Option<GlobalHotkeyKey> {
    match tok {
        "space" => return Some(GlobalHotkeyKey::Space),
        "tab" => return Some(GlobalHotkeyKey::Tab),
        "enter" => return Some(GlobalHotkeyKey::Enter),
        "escape" => return Some(GlobalHotkeyKey::Escape),
        "backspace" => return Some(GlobalHotkeyKey::Backspace),
        "delete" => return Some(GlobalHotkeyKey::Delete),
        "insert" => return Some(GlobalHotkeyKey::Insert),
        "home" => return Some(GlobalHotkeyKey::Home),
        "end" => return Some(GlobalHotkeyKey::End),
        "pageup" => return Some(GlobalHotkeyKey::PageUp),
        "pagedown" => return Some(GlobalHotkeyKey::PageDown),
        "up" => return Some(GlobalHotkeyKey::Up),
        "down" => return Some(GlobalHotkeyKey::Down),
        "left" => return Some(GlobalHotkeyKey::Left),
        "right" => return Some(GlobalHotkeyKey::Right),
        "~" => return Some(GlobalHotkeyKey::Char('`')),
        "+" => return Some(GlobalHotkeyKey::Char('=')),
        _ => {}
    }

    if let Some(num_str) = tok.strip_prefix('f')
        && !num_str.is_empty()
        && let Ok(n) = num_str.parse::<u8>()
        && (1..=24).contains(&n)
    {
        return Some(GlobalHotkeyKey::Function(n));
    }

    let mut chars = tok.chars();
    let ch = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    let lower = ch.to_ascii_lowercase();
    if lower.is_ascii_alphanumeric()
        || matches!(
            lower,
            '`' | '-' | '=' | '[' | ']' | '\\' | ';' | '\'' | ',' | '.' | '/'
        )
    {
        Some(GlobalHotkeyKey::Char(lower))
    } else {
        None
    }
}

/// Process-wide OS global hotkey registration controller shared via `AppSharedContext`.
pub struct GlobalQuakeHotkeyManager {
    registered: AtomicBool,
    state: Mutex<ManagerState>,
}

struct ManagerState {
    desired_enabled: bool,
    desired_chord: Option<String>,
    desired_allow_x11: bool,
    active_spec: Option<ParsedGlobalHotkey>,
    backend: PlatformBackend,
    trigger_tx: mpsc::UnboundedSender<()>,
}

impl std::fmt::Debug for GlobalQuakeHotkeyManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let guard = self.state.lock();
        f.debug_struct("GlobalQuakeHotkeyManager")
            .field("registered", &self.registered.load(Ordering::Relaxed))
            .field("desired_enabled", &guard.desired_enabled)
            .field("desired_chord", &guard.desired_chord)
            .finish_non_exhaustive()
    }
}

impl GlobalQuakeHotkeyManager {
    /// Creates a new idle global hotkey manager and its asynchronous trigger receiver.
    ///
    /// Spawns zero background threads until [`Self::sync`] enables a hotkey.
    #[must_use]
    pub fn new() -> (Arc<Self>, mpsc::UnboundedReceiver<()>) {
        let (trigger_tx, trigger_rx) = mpsc::unbounded_channel();
        let manager = Arc::new(Self {
            registered: AtomicBool::new(false),
            state: Mutex::new(ManagerState {
                desired_enabled: false,
                desired_chord: None,
                desired_allow_x11: false,
                active_spec: None,
                backend: PlatformBackend::new(),
                trigger_tx,
            }),
        });
        (manager, trigger_rx)
    }

    /// Returns `true` when the OS global hotkey is currently registered and active.
    #[inline]
    pub fn is_registered(&self) -> bool {
        self.registered.load(Ordering::Acquire)
    }

    /// Returns the currently requested hotkey chord string (if Quake mode is enabled).
    pub fn active_chord(&self) -> Option<String> {
        let guard = self.state.lock();
        if guard.desired_enabled {
            guard.desired_chord.clone()
        } else {
            None
        }
    }

    /// Synchronizes the OS global hotkey registration with the current Quake configuration.
    ///
    /// Returns `true` when an OS-level global hotkey is live after this call.
    pub fn sync(&self, enabled: bool, chord: Option<&str>, allow_x11_grab: bool) -> bool {
        let mut guard = self.state.lock();
        let trimmed = chord
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let parsed = if enabled {
            trimmed
                .as_deref()
                .and_then(|c| parse_global_hotkey(c, KeybindingPlatform::current()))
        } else {
            None
        };

        // Fast-path no-op when desired state & registration status already match.
        let currently_registered = self.registered.load(Ordering::Acquire);
        if guard.desired_enabled == enabled
            && guard.desired_chord == trimmed
            && guard.desired_allow_x11 == allow_x11_grab
            && guard.active_spec == parsed
            && (!enabled || parsed.is_none() || currently_registered)
        {
            return currently_registered;
        }

        guard.desired_enabled = enabled;
        guard.desired_chord.clone_from(&trimmed);
        guard.desired_allow_x11 = allow_x11_grab;

        if enabled && trimmed.is_some() && parsed.is_none() {
            tracing::warn!(
                chord = ?trimmed,
                "Quake global hotkey chord cannot be registered system-wide (requires a modifier or F1-F24)"
            );
        }

        let tx = guard.trigger_tx.clone();
        let registered = guard.backend.apply(parsed, allow_x11_grab, tx);
        guard.active_spec = if registered { parsed } else { None };
        self.registered.store(registered, Ordering::Release);

        if enabled && let Some(ref c) = trimmed {
            if registered {
                tracing::info!(chord = %c, "registered OS global Quake hotkey");
            } else {
                tracing::warn!(
                    chord = %c,
                    "failed to register OS global Quake hotkey (may conflict with another application or compositor)"
                );
            }
        }
        registered
    }

    /// Unregisters any active OS global hotkey and tears down any background listener thread.
    pub fn shutdown(&self) {
        let mut guard = self.state.lock();
        guard.desired_enabled = false;
        guard.desired_chord = None;
        guard.active_spec = None;
        guard.backend.shutdown();
        self.registered.store(false, Ordering::Release);
    }
}

impl Drop for GlobalQuakeHotkeyManager {
    fn drop(&mut self) {
        self.shutdown();
    }
}

// =================================================================================================
// Windows Win32 RegisterHotKey Backend
// =================================================================================================

#[cfg(any(target_os = "windows", test))]
#[allow(
    dead_code,
    reason = "pure Win32 VK/modifier mapping helper is compiled on all targets for cross-platform unit tests"
)]
pub(crate) fn win32_hotkey_codes(spec: ParsedGlobalHotkey) -> Option<(u32, u32)> {
    const MOD_ALT: u32 = 0x0001;
    const MOD_CONTROL: u32 = 0x0002;
    const MOD_SHIFT: u32 = 0x0004;
    const MOD_WIN: u32 = 0x0008;
    const MOD_NOREPEAT: u32 = 0x4000;

    let mut mods = MOD_NOREPEAT;
    if spec.alt {
        mods |= MOD_ALT;
    }
    if spec.ctrl {
        mods |= MOD_CONTROL;
    }
    if spec.shift {
        mods |= MOD_SHIFT;
    }
    if spec.cmd {
        mods |= MOD_WIN;
    }

    let vk: u32 = match spec.key {
        GlobalHotkeyKey::Char(ch) => match ch {
            'a'..='z' => u32::from(ch.to_ascii_uppercase() as u8),
            '0'..='9' => u32::from(ch as u8),
            '`' => 0xC0,  // VK_OEM_3
            '-' => 0xBD,  // VK_OEM_MINUS
            '=' => 0xBB,  // VK_OEM_PLUS
            '[' => 0xDB,  // VK_OEM_4
            ']' => 0xDD,  // VK_OEM_6
            '\\' => 0xDC, // VK_OEM_5
            ';' => 0xBA,  // VK_OEM_1
            '\'' => 0xDE, // VK_OEM_7
            ',' => 0xBC,  // VK_OEM_COMMA
            '.' => 0xBE,  // VK_OEM_PERIOD
            '/' => 0xBF,  // VK_OEM_2
            _ => return None,
        },
        GlobalHotkeyKey::Function(n) if (1..=24).contains(&n) => 0x70 + u32::from(n - 1),
        GlobalHotkeyKey::Function(_) => return None,
        GlobalHotkeyKey::Space => 0x20,
        GlobalHotkeyKey::Tab => 0x09,
        GlobalHotkeyKey::Enter => 0x0D,
        GlobalHotkeyKey::Escape => 0x1B,
        GlobalHotkeyKey::Backspace => 0x08,
        GlobalHotkeyKey::Delete => 0x2E,
        GlobalHotkeyKey::Insert => 0x2D,
        GlobalHotkeyKey::Home => 0x24,
        GlobalHotkeyKey::End => 0x23,
        GlobalHotkeyKey::PageUp => 0x21,
        GlobalHotkeyKey::PageDown => 0x22,
        GlobalHotkeyKey::Left => 0x25,
        GlobalHotkeyKey::Up => 0x26,
        GlobalHotkeyKey::Right => 0x27,
        GlobalHotkeyKey::Down => 0x28,
    };

    Some((mods, vk))
}

#[cfg(target_os = "windows")]
mod platform_impl {
    use super::{ParsedGlobalHotkey, win32_hotkey_codes};
    use parking_lot::Mutex;
    use std::sync::Arc;
    use std::sync::mpsc as std_mpsc;
    use std::thread::JoinHandle;
    use std::time::Duration;
    use tokio::sync::mpsc;

    const WM_QUIT: u32 = 0x0012;
    const WM_HOTKEY: u32 = 0x0312;
    const WM_APP_SYNC: u32 = 0x8001;
    const PM_NOREMOVE: u32 = 0x0000;
    /// Per Win32 docs, thread-level hotkey IDs must be in `0x0000..=0xBFFF`.
    const QUAKE_HOTKEY_ID: i32 = 0x5051;

    #[repr(C)]
    #[derive(Default)]
    pub(super) struct WinMsg {
        pub hwnd: isize,
        pub message: u32,
        pub wparam: usize,
        pub lparam: isize,
        pub time: u32,
        pub pt_x: i32,
        pub pt_y: i32,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn PeekMessageW(
            lp_msg: *mut WinMsg,
            hwnd: isize,
            w_msg_filter_min: u32,
            w_msg_filter_max: u32,
            w_remove_msg: u32,
        ) -> i32;
        fn GetMessageW(
            lp_msg: *mut WinMsg,
            hwnd: isize,
            w_msg_filter_min: u32,
            w_msg_filter_max: u32,
        ) -> i32;
        fn PostThreadMessageW(id_thread: u32, msg: u32, wparam: usize, lparam: isize) -> i32;
        fn RegisterHotKey(hwnd: isize, id: i32, fs_modifiers: u32, vk: u32) -> i32;
        fn UnregisterHotKey(hwnd: isize, id: i32) -> i32;
        fn AllowSetForegroundWindow(dw_process_id: u32) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThreadId() -> u32;
        fn GetCurrentProcessId() -> u32;
    }

    struct PendingSync {
        spec: Option<ParsedGlobalHotkey>,
        ack: Option<std_mpsc::SyncSender<bool>>,
    }

    struct WorkerHandle {
        thread_id: u32,
        pending: Arc<Mutex<PendingSync>>,
        join: Option<JoinHandle<()>>,
    }

    pub(super) struct PlatformBackend {
        worker: Option<WorkerHandle>,
    }

    impl PlatformBackend {
        pub(super) const fn new() -> Self {
            Self { worker: None }
        }

        fn ensure_worker(
            &mut self,
            trigger_tx: mpsc::UnboundedSender<()>,
        ) -> Option<&WorkerHandle> {
            if self.worker.is_none() {
                let pending = Arc::new(Mutex::new(PendingSync {
                    spec: None,
                    ack: None,
                }));
                let pending_thread = Arc::clone(&pending);
                let (ready_tx, ready_rx) = std_mpsc::sync_channel::<u32>(1);

                let Ok(join) = std::thread::Builder::new()
                    .name("pawsh-quake-hotkey".to_string())
                    .spawn(move || {
                        run_win32_hotkey_loop(&ready_tx, &pending_thread, &trigger_tx);
                    })
                else {
                    return None;
                };

                let Ok(thread_id) = ready_rx.recv_timeout(Duration::from_secs(2)) else {
                    return None;
                };
                self.worker = Some(WorkerHandle {
                    thread_id,
                    pending,
                    join: Some(join),
                });
            }
            self.worker.as_ref()
        }

        pub(super) fn apply(
            &mut self,
            spec: Option<ParsedGlobalHotkey>,
            _allow_x11_grab: bool,
            trigger_tx: mpsc::UnboundedSender<()>,
        ) -> bool {
            if spec.is_none() && self.worker.is_none() {
                return false;
            }
            let Some(worker) = self.ensure_worker(trigger_tx) else {
                return false;
            };

            let (ack_tx, ack_rx) = std_mpsc::sync_channel::<bool>(1);
            {
                let mut guard = worker.pending.lock();
                guard.spec = spec;
                guard.ack = Some(ack_tx);
            }
            // SAFETY: `worker.thread_id` is a live thread with an initialized Win32 message queue.
            let posted = unsafe { PostThreadMessageW(worker.thread_id, WM_APP_SYNC, 0, 0) };
            if posted == 0 {
                return false;
            }
            ack_rx
                .recv_timeout(Duration::from_millis(500))
                .unwrap_or(false)
        }

        pub(super) fn shutdown(&mut self) {
            if let Some(mut worker) = self.worker.take() {
                {
                    let mut guard = worker.pending.lock();
                    guard.spec = None;
                    guard.ack = None;
                }
                // SAFETY: Posting `WM_QUIT` terminates `GetMessageW` cleanly on the worker thread.
                unsafe {
                    let _ = PostThreadMessageW(worker.thread_id, WM_QUIT, 0, 0);
                }
                if let Some(join) = worker.join.take() {
                    let _ = join.join();
                }
            }
        }
    }

    fn run_win32_hotkey_loop(
        ready_tx: &std_mpsc::SyncSender<u32>,
        pending: &Mutex<PendingSync>,
        trigger_tx: &mpsc::UnboundedSender<()>,
    ) {
        let mut msg = WinMsg::default();
        // Force creation of the thread message queue before publishing `thread_id`.
        // SAFETY: `msg` is a valid stack-allocated `MSG` struct; `PeekMessageW` initializes the queue.
        unsafe {
            let _ = PeekMessageW(&raw mut msg, 0, 0, 0, PM_NOREMOVE);
        }
        // SAFETY: `GetCurrentThreadId` has no preconditions.
        let tid = unsafe { GetCurrentThreadId() };
        let _ = ready_tx.send(tid);

        let mut is_registered = false;

        loop {
            // SAFETY: `msg` is a valid stack-allocated `MSG` out-parameter.
            let status = unsafe { GetMessageW(&raw mut msg, 0, 0, 0) };
            if status <= 0 {
                break;
            }
            match msg.message {
                WM_HOTKEY => {
                    if msg.wparam == QUAKE_HOTKEY_ID.cast_unsigned() as usize {
                        // Transfer Windows's `WM_HOTKEY` foreground-activation grant to this
                        // process so GPUI's UI thread can call `SetForegroundWindow` reliably
                        // without focus bounce or flicker.
                        // SAFETY: `GetCurrentProcessId` and `AllowSetForegroundWindow` accept
                        // scalar process IDs with no aliasing pointers.
                        unsafe {
                            let _ = AllowSetForegroundWindow(GetCurrentProcessId());
                        }
                        tracing::debug!("OS global Quake hotkey triggered");
                        let _ = trigger_tx.send(());
                    }
                }
                WM_APP_SYNC => {
                    let (desired, ack) = {
                        let mut guard = pending.lock();
                        (guard.spec, guard.ack.take())
                    };
                    if is_registered {
                        // SAFETY: Unregisters the thread-owned hotkey previously registered with `QUAKE_HOTKEY_ID`.
                        unsafe {
                            let _ = UnregisterHotKey(0, QUAKE_HOTKEY_ID);
                        }
                        is_registered = false;
                    }
                    if let Some(spec) = desired
                        && let Some((mods, vk)) = win32_hotkey_codes(spec)
                    {
                        // SAFETY: Registers a thread-owned hotkey (`hwnd = 0`) with valid `QUAKE_HOTKEY_ID`.
                        let ok = unsafe { RegisterHotKey(0, QUAKE_HOTKEY_ID, mods, vk) };
                        is_registered = ok != 0;
                    }
                    if let Some(ack_tx) = ack {
                        let _ = ack_tx.send(is_registered);
                    }
                }
                _ => {}
            }
        }

        if is_registered {
            // SAFETY: Final cleanup of the thread-owned hotkey before thread exit.
            unsafe {
                let _ = UnregisterHotKey(0, QUAKE_HOTKEY_ID);
            }
        }
    }
}

// =================================================================================================
// macOS Carbon HIToolbox RegisterEventHotKey Backend (Zero TCC Accessibility Prompt)
// =================================================================================================

#[cfg(any(target_os = "macos", test))]
#[allow(
    dead_code,
    reason = "pure Carbon virtual keycode/modifier mapping helper is compiled on all targets for unit tests"
)]
pub(crate) fn macos_carbon_hotkey_codes(spec: ParsedGlobalHotkey) -> Option<(u32, u32)> {
    const CMD_KEY: u32 = 1 << 8;
    const SHIFT_KEY: u32 = 1 << 9;
    const OPTION_KEY: u32 = 1 << 11;
    const CONTROL_KEY: u32 = 1 << 12;

    let mut mods = 0u32;
    if spec.cmd {
        mods |= CMD_KEY;
    }
    if spec.shift {
        mods |= SHIFT_KEY;
    }
    if spec.alt {
        mods |= OPTION_KEY;
    }
    if spec.ctrl {
        mods |= CONTROL_KEY;
    }

    let keycode: u32 = match spec.key {
        GlobalHotkeyKey::Char(ch) => match ch {
            'a' => 0x00,
            's' => 0x01,
            'd' => 0x02,
            'f' => 0x03,
            'h' => 0x04,
            'g' => 0x05,
            'z' => 0x06,
            'x' => 0x07,
            'c' => 0x08,
            'v' => 0x09,
            'b' => 0x0B,
            'q' => 0x0C,
            'w' => 0x0D,
            'e' => 0x0E,
            'r' => 0x0F,
            'y' => 0x10,
            't' => 0x11,
            '1' => 0x12,
            '2' => 0x13,
            '3' => 0x14,
            '4' => 0x15,
            '6' => 0x16,
            '5' => 0x17,
            '=' => 0x18,
            '9' => 0x19,
            '7' => 0x1A,
            '-' => 0x1B,
            '8' => 0x1C,
            '0' => 0x1D,
            ']' => 0x1E,
            'o' => 0x1F,
            'u' => 0x20,
            '[' => 0x21,
            'i' => 0x22,
            'p' => 0x23,
            'l' => 0x25,
            'j' => 0x26,
            '\'' => 0x27,
            'k' => 0x28,
            ';' => 0x29,
            '\\' => 0x2A,
            ',' => 0x2B,
            '/' => 0x2C,
            'n' => 0x2D,
            'm' => 0x2E,
            '.' => 0x2F,
            '`' => 0x32,
            _ => return None,
        },
        GlobalHotkeyKey::Function(n) => match n {
            1 => 0x7A,
            2 => 0x78,
            3 => 0x63,
            4 => 0x76,
            5 => 0x60,
            6 => 0x61,
            7 => 0x62,
            8 => 0x64,
            9 => 0x65,
            10 => 0x6D,
            11 => 0x67,
            12 => 0x6F,
            13 => 0x69,
            14 => 0x6B,
            15 => 0x71,
            16 => 0x6A,
            17 => 0x40,
            18 => 0x4F,
            19 => 0x50,
            20 => 0x5A,
            _ => return None,
        },
        GlobalHotkeyKey::Enter => 0x24,
        GlobalHotkeyKey::Tab => 0x30,
        GlobalHotkeyKey::Space => 0x31,
        GlobalHotkeyKey::Backspace => 0x33,
        GlobalHotkeyKey::Escape => 0x35,
        GlobalHotkeyKey::Delete => 0x75,
        GlobalHotkeyKey::Insert => 0x72, // kVK_Help
        GlobalHotkeyKey::Home => 0x73,
        GlobalHotkeyKey::PageUp => 0x74,
        GlobalHotkeyKey::End => 0x77,
        GlobalHotkeyKey::PageDown => 0x79,
        GlobalHotkeyKey::Left => 0x7B,
        GlobalHotkeyKey::Right => 0x7C,
        GlobalHotkeyKey::Down => 0x7D,
        GlobalHotkeyKey::Up => 0x7E,
    };

    Some((keycode, mods))
}

#[cfg(target_os = "macos")]
mod platform_impl {
    use super::{ParsedGlobalHotkey, macos_carbon_hotkey_codes};
    use std::ffi::c_void;
    use tokio::sync::mpsc;

    type EventTargetRef = *mut c_void;
    type EventHandlerRef = *mut c_void;
    type EventHandlerCallRef = *mut c_void;
    type EventRef = *mut c_void;
    type EventHotKeyRef = *mut c_void;
    type EventHandlerUpp = unsafe extern "C" fn(EventHandlerCallRef, EventRef, *mut c_void) -> i32;

    const K_EVENT_CLASS_KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
    const K_EVENT_HOT_KEY_PRESSED: u32 = 5;
    const QUAKE_SIGNATURE: u32 = u32::from_be_bytes(*b"PWSH");
    const QUAKE_HOTKEY_ID: u32 = 1;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct EventTypeSpec {
        event_class: u32,
        event_kind: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct EventHotKeyId {
        signature: u32,
        id: u32,
    }

    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        fn GetApplicationEventTarget() -> EventTargetRef;
        fn InstallEventHandler(
            in_target: EventTargetRef,
            in_handler: EventHandlerUpp,
            in_num_types: u32,
            in_list: *const EventTypeSpec,
            in_user_data: *mut c_void,
            out_ref: *mut EventHandlerRef,
        ) -> i32;
        fn RemoveEventHandler(in_handler_ref: EventHandlerRef) -> i32;
        fn RegisterEventHotKey(
            in_hot_key_code: u32,
            in_hot_key_modifiers: u32,
            in_hot_key_id: EventHotKeyId,
            in_target: EventTargetRef,
            in_options: u32,
            out_ref: *mut EventHotKeyRef,
        ) -> i32;
        fn UnregisterEventHotKey(in_hot_key: EventHotKeyRef) -> i32;
    }

    unsafe extern "C" fn carbon_hotkey_callback(
        _next_handler: EventHandlerCallRef,
        _event: EventRef,
        user_data: *mut c_void,
    ) -> i32 {
        if !user_data.is_null() {
            // SAFETY: `user_data` points to the heap-allocated `UnboundedSender<()>` owned by
            // `PlatformBackend` and kept alive until after `RemoveEventHandler` completes.
            let tx = unsafe { &*user_data.cast::<mpsc::UnboundedSender<()>>() };
            let _ = tx.send(());
        }
        0 // noErr
    }

    pub(super) struct PlatformBackend {
        handler_ref: usize,
        hotkey_ref: usize,
        user_data: usize,
    }

    impl PlatformBackend {
        pub(super) const fn new() -> Self {
            Self {
                handler_ref: 0,
                hotkey_ref: 0,
                user_data: 0,
            }
        }

        fn ensure_handler(&mut self, trigger_tx: mpsc::UnboundedSender<()>) -> bool {
            if self.handler_ref != 0 {
                return true;
            }
            let boxed_tx = Box::into_raw(Box::new(trigger_tx));
            let spec = EventTypeSpec {
                event_class: K_EVENT_CLASS_KEYBOARD,
                event_kind: K_EVENT_HOT_KEY_PRESSED,
            };
            let mut out_handler: EventHandlerRef = std::ptr::null_mut();
            // SAFETY: Called on AppKit main thread with valid `EventTypeSpec`, callback, and
            // `boxed_tx` kept alive until after `RemoveEventHandler`.
            let status = unsafe {
                let target = GetApplicationEventTarget();
                if target.is_null() {
                    -1
                } else {
                    InstallEventHandler(
                        target,
                        carbon_hotkey_callback,
                        1,
                        &raw const spec,
                        boxed_tx.cast::<c_void>(),
                        &raw mut out_handler,
                    )
                }
            };
            if status == 0 && !out_handler.is_null() {
                self.handler_ref = out_handler as usize;
                self.user_data = boxed_tx as usize;
                true
            } else {
                // SAFETY: Handler installation failed so Carbon holds no pointer to `boxed_tx`.
                unsafe {
                    drop(Box::from_raw(boxed_tx));
                }
                false
            }
        }

        fn unregister_hotkey(&mut self) {
            if self.hotkey_ref != 0 {
                let handle = self.hotkey_ref as EventHotKeyRef;
                // SAFETY: `handle` was returned by `RegisterEventHotKey`.
                unsafe {
                    let _ = UnregisterEventHotKey(handle);
                }
                self.hotkey_ref = 0;
            }
        }

        pub(super) fn apply(
            &mut self,
            spec: Option<ParsedGlobalHotkey>,
            _allow_x11_grab: bool,
            trigger_tx: mpsc::UnboundedSender<()>,
        ) -> bool {
            self.unregister_hotkey();
            let Some(spec) = spec else {
                return false;
            };
            let Some((keycode, mods)) = macos_carbon_hotkey_codes(spec) else {
                return false;
            };
            if !self.ensure_handler(trigger_tx) {
                return false;
            }
            let id = EventHotKeyId {
                signature: QUAKE_SIGNATURE,
                id: QUAKE_HOTKEY_ID,
            };
            let mut out_hotkey: EventHotKeyRef = std::ptr::null_mut();
            // SAFETY: Called on main thread against live `GetApplicationEventTarget()`.
            let status = unsafe {
                let target = GetApplicationEventTarget();
                if target.is_null() {
                    -1
                } else {
                    RegisterEventHotKey(keycode, mods, id, target, 0, &raw mut out_hotkey)
                }
            };
            if status == 0 && !out_hotkey.is_null() {
                self.hotkey_ref = out_hotkey as usize;
                true
            } else {
                false
            }
        }

        pub(super) fn shutdown(&mut self) {
            self.unregister_hotkey();
            if self.handler_ref != 0 {
                let handle = self.handler_ref as EventHandlerRef;
                // SAFETY: Removes the installed Carbon event handler before freeing `user_data`.
                unsafe {
                    let _ = RemoveEventHandler(handle);
                }
                self.handler_ref = 0;
            }
            if self.user_data != 0 {
                let ptr = self.user_data as *mut mpsc::UnboundedSender<()>;
                // SAFETY: `self.handler_ref` has been removed, so no further callbacks can fire.
                unsafe {
                    drop(Box::from_raw(ptr));
                }
                self.user_data = 0;
            }
        }
    }
}

// =================================================================================================
// Linux X11 Runtime-Loaded `libX11.so.6` XGrabKey Backend (Zero Link Dependency)
// =================================================================================================

#[cfg(any(all(unix, not(target_os = "macos")), test))]
#[allow(
    dead_code,
    reason = "pure X11 keysym/modifier mapping helper is compiled on all targets for unit tests"
)]
pub(crate) fn x11_hotkey_keysym_and_mods(spec: ParsedGlobalHotkey) -> Option<(u32, u32)> {
    const SHIFT_MASK: u32 = 1 << 0;
    const CONTROL_MASK: u32 = 1 << 2;
    const MOD1_MASK: u32 = 1 << 3; // Alt
    const MOD4_MASK: u32 = 1 << 6; // Super / Meta

    let mut mods = 0u32;
    if spec.shift {
        mods |= SHIFT_MASK;
    }
    if spec.ctrl {
        mods |= CONTROL_MASK;
    }
    if spec.alt {
        mods |= MOD1_MASK;
    }
    if spec.cmd {
        mods |= MOD4_MASK;
    }

    let keysym: u32 = match spec.key {
        GlobalHotkeyKey::Char(ch) => ch as u32, // ASCII == Latin-1 X11 KeySym
        GlobalHotkeyKey::Function(n) if (1..=24).contains(&n) => 0xFFBE + u32::from(n - 1),
        GlobalHotkeyKey::Function(_) => return None,
        GlobalHotkeyKey::Space => 0x0020,
        GlobalHotkeyKey::Backspace => 0xFF08,
        GlobalHotkeyKey::Tab => 0xFF09,
        GlobalHotkeyKey::Enter => 0xFF0D,
        GlobalHotkeyKey::Escape => 0xFF1B,
        GlobalHotkeyKey::Home => 0xFF50,
        GlobalHotkeyKey::Left => 0xFF51,
        GlobalHotkeyKey::Up => 0xFF52,
        GlobalHotkeyKey::Right => 0xFF53,
        GlobalHotkeyKey::Down => 0xFF54,
        GlobalHotkeyKey::PageUp => 0xFF55,
        GlobalHotkeyKey::PageDown => 0xFF56,
        GlobalHotkeyKey::End => 0xFF57,
        GlobalHotkeyKey::Insert => 0xFF63,
        GlobalHotkeyKey::Delete => 0xFFFF,
    };

    Some((keysym, mods))
}

#[cfg(all(unix, not(target_os = "macos")))]
mod platform_impl {
    use super::{ParsedGlobalHotkey, x11_hotkey_keysym_and_mods};
    use parking_lot::Mutex;
    use std::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc as std_mpsc;
    use std::thread::JoinHandle;
    use std::time::Duration;
    use tokio::sync::mpsc;

    const RTLD_LAZY: c_int = 1;
    const KEY_PRESS: c_int = 2;
    const GRAB_MODE_ASYNC: c_int = 1;
    const LOCK_MASK: u32 = 1 << 1; // CapsLock
    const MOD2_MASK: u32 = 1 << 4; // NumLock
    const RELEVANT_MOD_MASK: u32 = (1 << 0) | (1 << 2) | (1 << 3) | (1 << 6);
    const POLLIN: i16 = 0x0001;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct PollFd {
        fd: c_int,
        events: i16,
        revents: i16,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct XKeyEvent {
        _kind: c_int,
        _serial: c_ulong,
        _send_event: c_int,
        _display: *mut c_void,
        _window: c_ulong,
        _root: c_ulong,
        _subwindow: c_ulong,
        _time: c_ulong,
        _x: c_int,
        _y: c_int,
        _x_root: c_int,
        _y_root: c_int,
        state: c_uint,
        keycode: c_uint,
        _same_screen: c_int,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    union XEvent {
        kind: c_int,
        xkey: XKeyEvent,
        _pad: [c_long; 24],
    }

    type XErrorHandler = unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int;

    static X11_GRAB_ERROR: AtomicBool = AtomicBool::new(false);

    unsafe extern "C" fn non_fatal_x_error_handler(_dpy: *mut c_void, _err: *mut c_void) -> c_int {
        X11_GRAB_ERROR.store(true, Ordering::Release);
        0
    }

    #[cfg_attr(target_os = "linux", link(name = "dl"))]
    unsafe extern "C" {
        fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        fn dlclose(handle: *mut c_void) -> c_int;
    }

    unsafe extern "C" {
        fn pipe(fds: *mut c_int) -> c_int;
        fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
        fn write(fd: c_int, buf: *const c_void, count: usize) -> isize;
        fn close(fd: c_int) -> c_int;
        fn poll(fds: *mut PollFd, nfds: c_ulong, timeout: c_int) -> c_int;
    }

    struct X11Lib {
        handle: *mut c_void,
        open_display: unsafe extern "C" fn(*const c_char) -> *mut c_void,
        close_display: unsafe extern "C" fn(*mut c_void) -> c_int,
        default_root_window: unsafe extern "C" fn(*mut c_void) -> c_ulong,
        connection_number: unsafe extern "C" fn(*mut c_void) -> c_int,
        keysym_to_keycode: unsafe extern "C" fn(*mut c_void, c_ulong) -> u8,
        grab_key:
            unsafe extern "C" fn(*mut c_void, c_int, c_uint, c_ulong, c_int, c_int, c_int) -> c_int,
        ungrab_key: unsafe extern "C" fn(*mut c_void, c_int, c_uint, c_ulong) -> c_int,
        pending: unsafe extern "C" fn(*mut c_void) -> c_int,
        next_event: unsafe extern "C" fn(*mut c_void, *mut XEvent) -> c_int,
        sync: unsafe extern "C" fn(*mut c_void, c_int) -> c_int,
        set_error_handler: unsafe extern "C" fn(Option<XErrorHandler>) -> Option<XErrorHandler>,
    }

    impl X11Lib {
        fn load() -> Option<Self> {
            // SAFETY: `dlopen` with NUL-terminated library name.
            let handle = unsafe { dlopen(c"libX11.so.6".as_ptr(), RTLD_LAZY) };
            if handle.is_null() {
                return None;
            }
            macro_rules! sym {
                ($name:literal, $ty:ty) => {{
                    // SAFETY: `handle` is a valid dlopen handle and symbol name is NUL-terminated.
                    let ptr = unsafe { dlsym(handle, $name.as_ptr()) };
                    if ptr.is_null() {
                        // SAFETY: Clean up `handle` on missing symbol.
                        unsafe {
                            let _ = dlclose(handle);
                        }
                        return None;
                    }
                    // SAFETY: `dlsym` returned the exact Xlib C symbol matching `$ty`.
                    unsafe { std::mem::transmute::<*mut c_void, $ty>(ptr) }
                }};
            }

            Some(Self {
                handle,
                open_display: sym!(
                    c"XOpenDisplay",
                    unsafe extern "C" fn(*const c_char) -> *mut c_void
                ),
                close_display: sym!(c"XCloseDisplay", unsafe extern "C" fn(*mut c_void) -> c_int),
                default_root_window: sym!(
                    c"XDefaultRootWindow",
                    unsafe extern "C" fn(*mut c_void) -> c_ulong
                ),
                connection_number: sym!(
                    c"XConnectionNumber",
                    unsafe extern "C" fn(*mut c_void) -> c_int
                ),
                keysym_to_keycode: sym!(
                    c"XKeysymToKeycode",
                    unsafe extern "C" fn(*mut c_void, c_ulong) -> u8
                ),
                grab_key: sym!(
                    c"XGrabKey",
                    unsafe extern "C" fn(
                        *mut c_void,
                        c_int,
                        c_uint,
                        c_ulong,
                        c_int,
                        c_int,
                        c_int,
                    ) -> c_int
                ),
                ungrab_key: sym!(
                    c"XUngrabKey",
                    unsafe extern "C" fn(*mut c_void, c_int, c_uint, c_ulong) -> c_int
                ),
                pending: sym!(c"XPending", unsafe extern "C" fn(*mut c_void) -> c_int),
                next_event: sym!(
                    c"XNextEvent",
                    unsafe extern "C" fn(*mut c_void, *mut XEvent) -> c_int
                ),
                sync: sym!(c"XSync", unsafe extern "C" fn(*mut c_void, c_int) -> c_int),
                set_error_handler: sym!(
                    c"XSetErrorHandler",
                    unsafe extern "C" fn(Option<XErrorHandler>) -> Option<XErrorHandler>
                ),
            })
        }
    }

    impl Drop for X11Lib {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                // SAFETY: `self.handle` was opened by `dlopen`.
                unsafe {
                    let _ = dlclose(self.handle);
                }
                self.handle = std::ptr::null_mut();
            }
        }
    }

    struct PendingCommand {
        spec: Option<ParsedGlobalHotkey>,
        stop: bool,
        ack: Option<std_mpsc::SyncSender<bool>>,
    }

    struct WorkerHandle {
        wake_write_fd: c_int,
        pending: Arc<Mutex<PendingCommand>>,
        join: Option<JoinHandle<()>>,
    }

    pub(super) struct PlatformBackend {
        worker: Option<WorkerHandle>,
    }

    impl PlatformBackend {
        pub(super) const fn new() -> Self {
            Self { worker: None }
        }

        fn ensure_worker(
            &mut self,
            trigger_tx: mpsc::UnboundedSender<()>,
        ) -> Option<&WorkerHandle> {
            if self.worker.is_none() {
                let mut fds: [c_int; 2] = [0, 0];
                // SAFETY: `fds` points to a 2-element `c_int` array for POSIX `pipe`.
                if unsafe { pipe(fds.as_mut_ptr()) } != 0 {
                    return None;
                }
                let read_fd = fds[0];
                let write_fd = fds[1];
                let pending = Arc::new(Mutex::new(PendingCommand {
                    spec: None,
                    stop: false,
                    ack: None,
                }));
                let pending_thread = Arc::clone(&pending);
                let (ready_tx, ready_rx) = std_mpsc::sync_channel::<bool>(1);

                let Ok(join) = std::thread::Builder::new()
                    .name("pawsh-quake-x11-hotkey".to_string())
                    .spawn(move || {
                        run_x11_hotkey_loop(read_fd, &ready_tx, &pending_thread, &trigger_tx);
                        // SAFETY: `read_fd` is owned exclusively by this worker thread.
                        unsafe {
                            let _ = close(read_fd);
                        }
                    })
                else {
                    // SAFETY: Thread failed to start; close both pipe fds.
                    unsafe {
                        let _ = close(read_fd);
                        let _ = close(write_fd);
                    }
                    return None;
                };

                if !ready_rx
                    .recv_timeout(Duration::from_secs(2))
                    .unwrap_or(false)
                {
                    // SAFETY: Worker could not connect to X11 and exited; close write fd.
                    unsafe {
                        let _ = close(write_fd);
                    }
                    let _ = join.join();
                    return None;
                }

                self.worker = Some(WorkerHandle {
                    wake_write_fd: write_fd,
                    pending,
                    join: Some(join),
                });
            }
            self.worker.as_ref()
        }

        pub(super) fn apply(
            &mut self,
            spec: Option<ParsedGlobalHotkey>,
            allow_x11_grab: bool,
            trigger_tx: mpsc::UnboundedSender<()>,
        ) -> bool {
            let effective = if allow_x11_grab && std::env::var_os("DISPLAY").is_some() {
                spec
            } else {
                None
            };
            if effective.is_none() && self.worker.is_none() {
                return false;
            }
            let Some(worker) = self.ensure_worker(trigger_tx) else {
                return false;
            };
            let (ack_tx, ack_rx) = std_mpsc::sync_channel::<bool>(1);
            {
                let mut guard = worker.pending.lock();
                guard.spec = effective;
                guard.stop = false;
                guard.ack = Some(ack_tx);
            }
            let byte = 1u8;
            // SAFETY: Writes 1 wake byte to the open self-pipe fd.
            let _ = unsafe { write(worker.wake_write_fd, (&raw const byte).cast::<c_void>(), 1) };
            ack_rx
                .recv_timeout(Duration::from_millis(500))
                .unwrap_or(false)
        }

        pub(super) fn shutdown(&mut self) {
            if let Some(mut worker) = self.worker.take() {
                {
                    let mut guard = worker.pending.lock();
                    guard.spec = None;
                    guard.stop = true;
                    guard.ack = None;
                }
                let byte = 1u8;
                // SAFETY: Signals worker thread to exit and closes the write end of the self-pipe.
                unsafe {
                    let _ = write(worker.wake_write_fd, (&raw const byte).cast::<c_void>(), 1);
                    let _ = close(worker.wake_write_fd);
                }
                if let Some(join) = worker.join.take() {
                    let _ = join.join();
                }
            }
        }
    }

    fn run_x11_hotkey_loop(
        wake_read_fd: c_int,
        ready_tx: &std_mpsc::SyncSender<bool>,
        pending: &Mutex<PendingCommand>,
        trigger_tx: &mpsc::UnboundedSender<()>,
    ) {
        let Some(xlib) = X11Lib::load() else {
            let _ = ready_tx.send(false);
            return;
        };
        // SAFETY: Opens a dedicated X11 display connection for root-window hotkey grabs.
        let dpy = unsafe { (xlib.open_display)(std::ptr::null()) };
        if dpy.is_null() {
            let _ = ready_tx.send(false);
            return;
        }
        // SAFETY: `dpy` is non-null and owned exclusively by this thread.
        let root = unsafe { (xlib.default_root_window)(dpy) };
        // SAFETY: `dpy` is non-null and owned exclusively by this thread; `XConnectionNumber` returns its socket fd.
        let xfd = unsafe { (xlib.connection_number)(dpy) };
        let _ = ready_tx.send(true);

        let lock_masks = [0u32, LOCK_MASK, MOD2_MASK, LOCK_MASK | MOD2_MASK];
        let mut active_grab: Option<(c_int, u32)> = None;

        let ungrab = |dpy: *mut c_void, grab: &mut Option<(c_int, u32)>| {
            if let Some((kc, mods)) = grab.take() {
                for lm in lock_masks {
                    // SAFETY: Ungrabs previously grabbed keycode/modifier pair on `root`.
                    unsafe {
                        let _ = (xlib.ungrab_key)(dpy, kc, mods | lm, root);
                    }
                }
                // SAFETY: Flush ungrab requests to the X server.
                unsafe {
                    let _ = (xlib.sync)(dpy, 0);
                }
            }
        };

        let mut poll_fds = [
            PollFd {
                fd: xfd,
                events: POLLIN,
                revents: 0,
            },
            PollFd {
                fd: wake_read_fd,
                events: POLLIN,
                revents: 0,
            },
        ];

        loop {
            poll_fds[0].revents = 0;
            poll_fds[1].revents = 0;
            // SAFETY: `poll_fds` is a valid 2-element `pollfd` array.
            let ready = unsafe { poll(poll_fds.as_mut_ptr(), 2, -1) };
            if ready < 0 {
                continue;
            }

            if (poll_fds[1].revents & POLLIN) != 0 {
                let mut drain = [0u8; 32];
                // SAFETY: Drains pending wake bytes from `wake_read_fd`.
                let _ = unsafe {
                    read(
                        wake_read_fd,
                        drain.as_mut_ptr().cast::<c_void>(),
                        drain.len(),
                    )
                };

                let (desired, stop, ack) = {
                    let mut guard = pending.lock();
                    (guard.spec, guard.stop, guard.ack.take())
                };
                ungrab(dpy, &mut active_grab);
                if stop {
                    if let Some(ack_tx) = ack {
                        let _ = ack_tx.send(false);
                    }
                    break;
                }

                let mut ok = false;
                if let Some(spec) = desired
                    && let Some((keysym, mods)) = x11_hotkey_keysym_and_mods(spec)
                {
                    let sym_ulong = c_ulong::from(keysym);
                    // SAFETY: Queries X11 keycode for `sym_ulong` on our live `dpy`.
                    let kc = unsafe { (xlib.keysym_to_keycode)(dpy, sym_ulong) };
                    if kc != 0 {
                        let kc_int = c_int::from(kc);
                        X11_GRAB_ERROR.store(false, Ordering::Release);
                        // SAFETY: Temporarily installs non-fatal error handler to detect `BadAccess`.
                        let prev =
                            unsafe { (xlib.set_error_handler)(Some(non_fatal_x_error_handler)) };
                        for lm in lock_masks {
                            // SAFETY: Grabs keycode+modifiers asynchronously on the root window.
                            unsafe {
                                let _ = (xlib.grab_key)(
                                    dpy,
                                    kc_int,
                                    mods | lm,
                                    root,
                                    0,
                                    GRAB_MODE_ASYNC,
                                    GRAB_MODE_ASYNC,
                                );
                            }
                        }
                        // SAFETY: Synchronizes with X server to flush errors before restoring handler.
                        unsafe {
                            let _ = (xlib.sync)(dpy, 0);
                            let _ = (xlib.set_error_handler)(prev);
                        }
                        active_grab = Some((kc_int, mods));
                        if X11_GRAB_ERROR.load(Ordering::Acquire) {
                            ungrab(dpy, &mut active_grab);
                        } else {
                            ok = true;
                        }
                    }
                }
                if let Some(ack_tx) = ack {
                    let _ = ack_tx.send(ok);
                }
            }

            if (poll_fds[0].revents & POLLIN) != 0 {
                loop {
                    // SAFETY: Checks buffered X11 events without blocking.
                    let count = unsafe { (xlib.pending)(dpy) };
                    if count <= 0 {
                        break;
                    }
                    let mut ev = XEvent { _pad: [0; 24] };
                    // SAFETY: Reads next queued XEvent from `dpy`.
                    unsafe {
                        let _ = (xlib.next_event)(dpy, &raw mut ev);
                    }
                    // SAFETY: `ev.kind` is the common leading `int type` field of every `XEvent`.
                    let kind = unsafe { ev.kind };
                    if kind == KEY_PRESS
                        && let Some((kc, mods)) = active_grab
                    {
                        // SAFETY: `kind == KEY_PRESS` guarantees the `xkey` union variant is active.
                        let xkey = unsafe { ev.xkey };
                        if xkey.keycode == kc.cast_unsigned()
                            && (xkey.state & RELEVANT_MOD_MASK) == mods
                        {
                            let _ = trigger_tx.send(());
                        }
                    }
                }
            }
        }

        ungrab(dpy, &mut active_grab);
        // SAFETY: Closes our dedicated X11 connection before exiting.
        unsafe {
            let _ = (xlib.close_display)(dpy);
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
mod platform_impl {
    use super::ParsedGlobalHotkey;
    use tokio::sync::mpsc;

    pub(super) struct PlatformBackend;

    impl PlatformBackend {
        pub(super) const fn new() -> Self {
            Self
        }

        pub(super) fn apply(
            &mut self,
            _spec: Option<ParsedGlobalHotkey>,
            _allow_x11_grab: bool,
            _trigger_tx: mpsc::UnboundedSender<()>,
        ) -> bool {
            false
        }

        pub(super) fn shutdown(&mut self) {}
    }
}

use platform_impl::PlatformBackend;

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_config::KeybindingOverride;

    #[test]
    fn parse_global_hotkey_handles_default_and_edge_chords() {
        let backtick = parse_global_hotkey("ctrl-`", KeybindingPlatform::Other).unwrap();
        assert!(backtick.ctrl && !backtick.alt && !backtick.shift && !backtick.cmd);
        assert_eq!(backtick.key, GlobalHotkeyKey::Char('`'));

        let alt_space = parse_global_hotkey("Alt+Space", KeybindingPlatform::Other).unwrap();
        assert!(alt_space.alt && !alt_space.ctrl);
        assert_eq!(alt_space.key, GlobalHotkeyKey::Space);

        let minus = parse_global_hotkey("ctrl--", KeybindingPlatform::Other).unwrap();
        assert!(minus.ctrl);
        assert_eq!(minus.key, GlobalHotkeyKey::Char('-'));

        let bare_f12 = parse_global_hotkey("f12", KeybindingPlatform::Other).unwrap();
        assert!(!bare_f12.has_modifier());
        assert_eq!(bare_f12.key, GlobalHotkeyKey::Function(12));

        // Bare non-function keys without modifiers must be rejected so we never hijack typing.
        assert!(parse_global_hotkey("a", KeybindingPlatform::Other).is_none());
        assert!(parse_global_hotkey("space", KeybindingPlatform::Other).is_none());
        assert!(parse_global_hotkey("", KeybindingPlatform::Other).is_none());
    }

    #[test]
    fn effective_quake_hotkey_honors_keybindings_overrides_and_unbind() {
        let quake = QuakeSettings {
            enabled: true,
            hotkey: "alt-space".to_string(),
            ..QuakeSettings::default()
        };
        let empty = KeybindingsConfig::default();
        assert_eq!(
            effective_quake_hotkey(&quake, &empty, KeybindingPlatform::Other).as_deref(),
            Some("alt-space")
        );

        let mut custom = KeybindingsConfig::default();
        custom.set(
            "core.toggle_quake_window",
            KeybindingOverride::single("ctrl-shift-`"),
        );
        assert_eq!(
            effective_quake_hotkey(&quake, &custom, KeybindingPlatform::Other).as_deref(),
            Some("ctrl-shift-`")
        );

        let mut unbound = KeybindingsConfig::default();
        unbound.set("core.toggle_quake_window", KeybindingOverride::unbound());
        assert_eq!(
            effective_quake_hotkey(&quake, &unbound, KeybindingPlatform::Other),
            None
        );
    }

    #[test]
    fn platform_key_mappings_cover_default_and_common_chords() {
        let ctrl_grave = parse_global_hotkey("ctrl-`", KeybindingPlatform::Other).unwrap();
        assert_eq!(win32_hotkey_codes(ctrl_grave), Some((0x4002, 0xC0)));
        assert_eq!(macos_carbon_hotkey_codes(ctrl_grave), Some((0x32, 1 << 12)));
        assert_eq!(
            x11_hotkey_keysym_and_mods(ctrl_grave),
            Some((u32::from(b'`'), 1 << 2))
        );

        let cmd_shift_space =
            parse_global_hotkey("cmd-shift-space", KeybindingPlatform::MacOs).unwrap();
        assert_eq!(
            win32_hotkey_codes(cmd_shift_space),
            Some((0x4000 | 0x0004 | 0x0008, 0x20))
        );
        assert_eq!(
            macos_carbon_hotkey_codes(cmd_shift_space),
            Some((0x31, (1 << 8) | (1 << 9)))
        );
        assert_eq!(
            x11_hotkey_keysym_and_mods(cmd_shift_space),
            Some((0x0020, (1 << 0) | (1 << 6)))
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn win32_msg_struct_matches_platform_abi() {
        #[cfg(target_pointer_width = "64")]
        assert_eq!(size_of::<platform_impl::WinMsg>(), 48);
        #[cfg(target_pointer_width = "32")]
        assert_eq!(size_of::<platform_impl::WinMsg>(), 28);
    }
}
