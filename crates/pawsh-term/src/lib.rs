//! High-performance VT/ANSI terminal emulation engine and cross-platform local PTY transport.

pub mod engine;
pub mod pty;

pub use engine::{DEFAULT_SCROLLBACK_LINES, TerminalEngine};
pub use pty::LocalPtyTransport;
