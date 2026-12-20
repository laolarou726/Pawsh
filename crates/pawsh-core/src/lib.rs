//! Shared zero-UI, zero-SSH domain types, compact damage-tracked terminal snapshots,
//! core palette/surface descriptors, layout trees, and bounded async session transport traits.
//!
//! Layer 0 of the Pawsh workspace DAG: every other crate may depend on `pawsh-core`,
//! and `pawsh-core` has zero compile-time coupling to GPUI, SSH, or any plugin crate.

pub mod color;
pub mod id;
pub mod layout;
pub mod palette;
pub mod session;
pub mod terminal;
pub mod transport;

pub use color::{
    ColorParseError, ColorSpec, RgbColor, WcagLevel, best_contrast_text, contrast_ratio,
    format_hex_color, hsl_to_rgb, meets_wcag_aa, meets_wcag_aaa, parse_hex_color,
    relative_luminance, resolve_xterm_256, rgb_to_hsl, wcag_contrast_level,
};
pub use id::{PaneId, PluginId, SessionId, TabId};
pub use layout::{LayoutNode, SplitDirection};
pub use palette::{
    AnsiPalette, BackdropMode, SurfaceStyle, ThemeColorGroup, ThemeColorSlot, ThemeColors,
    ThemePalette, ThemeTone, is_valid_theme_id, slugify_theme_id,
};
pub use session::{
    ConnectionState, DEFAULT_OUTPUT_CHANNEL_CAPACITY, LOCAL_TRANSPORT_ID, LocalShellConfig,
    SessionControlEvent, SessionTarget, TransportControl, TransportPluginEvent, TransportStreams,
};
pub use terminal::{
    CellExtra, CellFlags, CompactCell, CursorShape, CursorState, KeyCode, Modifiers, MouseButton,
    MouseEventKind, PackedColor, RowFlags, SelectionPoint, TerminalCell, TerminalInputEvent,
    TerminalModeFlags, TerminalRow, TerminalSelection, TerminalSize, TerminalSnapshot,
};
pub use transport::{SessionTransport, TransportError};
