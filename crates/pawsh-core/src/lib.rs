//! Shared domain types, terminal state snapshots, layout trees, and transport traits for Pawsh.
//!
//! This crate has zero UI framework dependencies so it can be shared cleanly across
//! `pawsh-config`, `pawsh-term`, `pawsh-ssh`, and `pawsh-app`.

pub mod color;
pub mod id;
pub mod layout;
pub mod session;
pub mod terminal;
pub mod transport;

pub use color::{ColorSpec, RgbColor};
pub use id::{PaneId, ProfileId, SessionId, TabId};
pub use layout::{LayoutNode, SplitDirection};
pub use session::{
    AuthPrompt, AuthPromptKind, AuthResponse, ConnectionState, ConnectionTarget, HostKeyDecision,
    HostKeyPrompt, HostKeyStatus, LocalShellConfig, SessionEvent, SshAuthMethod, SshProfile,
    SshProfileSource,
};
pub use terminal::{
    CellFlags, CursorShape, CursorState, KeyCode, Modifiers, MouseButton, MouseEventKind,
    SelectionPoint, TerminalCell, TerminalInputEvent, TerminalModeFlags, TerminalSelection,
    TerminalSize, TerminalSnapshot,
};
pub use transport::{SessionTransport, TransportError};
