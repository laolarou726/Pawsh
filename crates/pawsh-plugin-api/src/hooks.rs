use bitflags::bitflags;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

bitflags! {
    /// Bitmask of optional lifecycle hooks subscribed to by currently active plugins.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct HookFlags: u64 {
        const ON_SESSION_OPENED        = 1 << 0;
        const ON_SESSION_CLOSED        = 1 << 1;
        const ON_STATE_CHANGED         = 1 << 2;
        const ON_TITLE_CHANGED         = 1 << 3;
        const ON_BELL                  = 1 << 4;
        const ON_RESIZE                = 1 << 5;
        const ON_TRANSPORT_INTERACTION = 1 << 6;
        const ON_ACTIVE_TAB_CHANGED    = 1 << 7;
        const ON_ACTIVE_PANE_CHANGED   = 1 << 8;
        const ON_APPEARANCE_CHANGED        = 1 << 9;
        const ON_TERMINAL_CONFIG           = 1 << 10;
        const ON_OUTPUT_BURST              = 1 << 11;
        const ON_LOCALE_CHANGED            = 1 << 12;
        const ON_SYSTEM_APPEARANCE_CHANGED = 1 << 13;
        const ON_COMMAND_BLOCK             = 1 << 14;
        const ON_FILE_DROP                 = 1 << 15;
        const ON_SYSTEM_POWER_NET          = 1 << 16;
        const ON_INTELLISENSE              = 1 << 17;
        const ON_CWD_CHANGED               = 1 << 18;
        const ON_COMMAND_FINISHED          = 1 << 19;
        const ON_TAB_LIFECYCLE             = 1 << 20;
        const ON_CONFIG_SAVED              = 1 << 21;
        /// Terminal progress updates (`OSC 9;4`).
        const ON_TERMINAL_PROGRESS         = 1 << 22;
        /// Terminal-initiated desktop notifications (`OSC 9`, `OSC 99`, `OSC 777`).
        const ON_TERMINAL_NOTIFICATION     = 1 << 23;
        /// Bounded terminal completed-line / stream output observation (`triggers`, `recorder`).
        const ON_LINE_OUTPUT               = 1 << 24;
        /// Synchronous pre-execution command guard (`env_isolation` dangerous command guard).
        const ON_COMMAND_INTERCEPT         = 1 << 25;
        /// External `config.toml` or `themes/*.toml` hot-reload notifications.
        const ON_CONFIG_RELOADED           = 1 << 26;
    }
}

/// Lock-free atomic hook mask shared across core workers and UI dispatchers.
///
/// Updated ONLY when plugins activate or deactivate. Hot paths check
/// `mask.is_active(flag)` with a single `Relaxed` atomic load (~0 ns predicted-not-taken branch).
#[derive(Clone, Debug, Default)]
pub struct ActiveHookMask {
    bits: Arc<AtomicU64>,
}

impl ActiveHookMask {
    pub fn new() -> Self {
        Self {
            bits: Arc::new(AtomicU64::new(0)),
        }
    }

    #[inline]
    pub fn load(&self) -> HookFlags {
        HookFlags::from_bits_truncate(self.bits.load(Ordering::Relaxed))
    }

    #[inline]
    pub fn is_active(&self, flag: HookFlags) -> bool {
        (self.bits.load(Ordering::Relaxed) & flag.bits()) != 0
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.bits.load(Ordering::Relaxed) == 0
    }

    #[inline]
    pub fn store(&self, flags: HookFlags) {
        self.bits.store(flags.bits(), Ordering::Release);
    }

    #[inline]
    pub fn raw_atomic(&self) -> &Arc<AtomicU64> {
        &self.bits
    }
}
