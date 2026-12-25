//! Shared zero-UI, zero-SSH domain types, compact damage-tracked terminal snapshots,
//! core palette/surface descriptors, layout trees, unified i18n, non-blocking rotating
//! logging, custom row highlighting, environment isolation descriptors, and bounded async
//! session transport traits.
//!
//! Layer 0 of the Pawsh workspace DAG: every other crate may depend on `pawsh-core`,
//! and `pawsh-core` has zero compile-time coupling to GPUI, SSH, or any plugin crate.

#[doc(hidden)]
pub use tracing as __tracing;

pub mod color;
pub mod desktop;
pub mod environment;
pub mod glob;
pub mod graphics;
pub mod highlight;
pub mod i18n;
pub mod id;
pub mod layout;
pub mod logging;
pub mod palette;
pub mod session;
pub mod terminal;
pub mod transport;

pub use color::{
    ColorParseError, ColorSpec, RgbColor, WcagLevel, best_contrast_text, contrast_ratio,
    format_hex_color, hsl_to_rgb, meets_wcag_aa, meets_wcag_aaa, parse_hex_color,
    relative_luminance, resolve_xterm_256, rgb_to_hsl, wcag_contrast_level,
};
pub use desktop::{
    DESKTOP_TILE_ATLAS_MAX, DESKTOP_TILE_BORDER, DESKTOP_TILE_INNER, DesktopBackBuffer,
    DesktopCapabilities, DesktopClipboardMode, DesktopCursorMode, DesktopCursorShape,
    DesktopCursorState, DesktopFramebuffer, DesktopInputEvent, DesktopKeyEvent,
    DesktopLiveSettings, DesktopModifiers, DesktopMouseButton, DesktopMouseButtons,
    DesktopPixelFormat, DesktopQualityPreset, DesktopRect, DesktopScalingMode, DesktopScancode,
    DesktopSession, DesktopSessionStreams, DesktopSize, DesktopSpecialKeyCombo, DesktopTelemetry,
    FrontFramebufferState, MAX_DESKTOP_CURSOR_DIM, MAX_DESKTOP_FRAMEBUFFER_BYTES,
    MAX_DESKTOP_HEIGHT, MAX_DESKTOP_WIDTH, SecretString, char_to_x11_keysym,
    key_name_to_xt_scancode, key_to_x11_keysym, rgb24_to_bgra_slice, rgb565_to_bgra_slice,
    rgba_to_bgra_in_place, rgba_to_bgra_slice, validate_desktop_dimensions,
};
pub use environment::{
    EnvironmentVisualStyle, RemoteCommandContext, SessionWatermark,
    foreground_process_matches_remote_tool, parse_interactive_remote_command,
};
pub use glob::{glob_match_bytes, glob_match_ci};
pub use graphics::{
    DEFAULT_GRAPHICS_MEMORY_BUDGET, ImagePlacement, ImageSourceRect, InlineImageData,
    InlineImageFormat, MAX_GRAPHICS_PAYLOAD_BYTES, MAX_INLINE_IMAGE_BYTES,
    MAX_INLINE_IMAGE_DIMENSION, MAX_INLINE_PLACEMENTS, VisibleImageClip, VisibleImagePlacement,
    empty_visible_images, validate_image_dimensions,
};
pub use highlight::{HighlightSpan, HighlightStyle, RowHighlighter};
pub use i18n::{
    CORE_BUNDLE_EN, CORE_BUNDLE_ZH_CN, CORE_BUNDLES, CoreKey, FormatArg, FormattedMessage,
    I18nBatch, I18nError, I18nRegistry, I18nScopeId, I18nSnapshot, Locale, LocalizedText,
    MessageKey, PluralCategory, TranslationBundle, current_locale, format_template,
    format_template_with_locale, global_i18n, global_i18n_arc, interpolate_template,
    set_global_locale, t, t_args, t_static, validate_template_placeholders,
};
pub use id::{PaneId, PluginId, SessionId, TabId, WindowId};
pub use layout::{
    ExtractedPane, LayoutNode, PaneBounds, PaneRect, SpatialDirection, SplitDirection,
};
pub use logging::{
    CRASH_LOG_PREFIX, DEFAULT_LOG_CHANNEL_CAPACITY, DEFAULT_MAX_CRASH_FILES, IsolatedPanicGuard,
    LOG_WRITER_BUF_CAPACITY, LogGuard, LogLevel, LogRotationConfig, LogStats, LogStatsSnapshot,
    NonBlockingLogSink, NonBlockingLogWriter, PluginLogger, active_log_file_path,
    enter_isolated_panic_scope, extract_panic_payload, format_utc_timestamp_compact,
    format_utc_timestamp_iso, is_in_isolated_panic_scope, list_crash_files, prune_crash_files,
    utc_date_tag, validate_writable_log_dir,
};
pub use palette::{
    AnsiPalette, BackdropMode, DARK_ACCENT_LUMINANCE_FLOOR, LIGHT_ACCENT_LUMINANCE_CEILING,
    SurfaceStyle, ThemeColorGroup, ThemeColorSlot, ThemeColors, ThemePalette, ThemeTone,
    adapt_accent_for_tone, is_valid_theme_id, slugify_theme_id,
};
pub use session::{
    CONTROL_NETWORK_CHANGED, CONTROL_SILENT_RECONNECT, CONTROL_SYSTEM_WAKE, ConnectionState,
    DEFAULT_LESSCHARSET, DEFAULT_OUTPUT_CHANNEL_CAPACITY, DEFAULT_UTF8_LOCALE, LOCAL_TRANSPORT_ID,
    LocalShellConfig, NoticeLevel, SessionControlEvent, SessionNotice, SessionTarget,
    TERMINAL_EVENT_CLIPBOARD_LOAD, TERMINAL_EVENT_NOTIFICATION, TERMINAL_EVENT_PROGRESS,
    TERMINAL_EVENT_SOURCE_ID, TerminalProtocolEvent, TransportControl, TransportPluginEvent,
    TransportStreams, Utf8LocaleEnvPlan, is_bare_utf8_locale, is_utf8_lesscharset,
    is_valid_utf8_locale, merge_wslenv_entries, plan_utf8_pty_locale_env,
};
pub use terminal::{
    CellExtra, CellFlags, ClipboardLoadRequest, ClipboardTarget, CommandBlock, CommandBlockId,
    CommandBlockState, CommandBlockVisualSpan, CompactCell, CursorBlinkStyle, CursorShape,
    CursorState, HyperlinkSpec, KeyCode, KeyEventKind, KittyKeyboardFlags, MAX_MINIMAP_RUNS,
    MINIMAP_RUN_BG_ONLY, MINIMAP_RUN_BOLD, MINIMAP_RUN_DIM, MinimapBucket, MinimapRun,
    MinimapSnapshot, Modifiers, ModifyOtherKeysMode, MouseButton, MouseEventKind,
    NotificationProtocol, Osc133Marker, PackedColor, RowFlags, ScrollbarMode, SearchMatch,
    SearchMatchSnapshot, SearchQuery, SelectionPoint, SessionScrollMetrics, TerminalCell,
    TerminalInputEvent, TerminalKeyEvent, TerminalModeFlags, TerminalNotification,
    TerminalNotificationUrgency, TerminalProgress, TerminalProgressState, TerminalRow,
    TerminalSelection, TerminalSize, TerminalSnapshot, empty_visible_blocks,
};
pub use transport::{SessionTransport, TransportError};
