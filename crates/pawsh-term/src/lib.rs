//! High-performance VT/ANSI terminal emulation engine, bounded local PTY transport,
//! and GPUI-free background session worker.

pub mod engine;
pub mod pty;
pub mod worker;

pub use engine::{DEFAULT_SCROLLBACK_LINES, TerminalEngine};
pub use pty::LocalPtyTransport;
pub use worker::{SessionWorkerHandle, WorkerConfig};
