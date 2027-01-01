//! Shared zero-UI, zero-SSH domain types, compact damage-tracked terminal snapshots,
//! core palette/surface descriptors, layout trees, unified i18n, non-blocking rotating
//! logging, custom row highlighting, environment isolation descriptors, and bounded async
//! session transport traits.
//!
//! Layer 0 of the Pawsh workspace DAG: every other crate may depend on `pawsh-core`,
//! and `pawsh-core` has zero compile-time coupling to GPUI, SSH, or any plugin crate.

#[doc(hidden)]
pub use tracing as __tracing;

pub mod appearance;
pub mod color;
pub mod connection_info;
pub mod desktop;
pub mod environment;
pub mod fmt;
pub mod fs;
pub mod glob;
pub mod graphics;
pub mod hex_dump;
pub mod highlight;
pub mod history;
pub mod i18n;
pub mod id;
pub mod layout;
pub mod logging;
pub mod num;
pub mod palette;
pub mod redaction;
pub mod session;
pub mod template;
pub mod terminal;
pub mod time;
pub mod transport;

pub use appearance::{
    AppearanceOverrides, BackgroundImageFit, GlobalAppearanceBaseline, ResolvedAppearance,
};
pub use color::{
    ColorParseError, ColorSpec, MINIMUM_CONTRAST_DISABLED, MINIMUM_CONTRAST_MAX, RgbColor,
    WcagLevel, best_contrast_text, contrast_ratio, enforce_minimum_contrast, format_hex_color,
    hsl_to_rgb, meets_wcag_aa, meets_wcag_aaa, parse_hex_color, relative_luminance,
    resolve_xterm_256, rgb_to_hsl, wcag_contrast_level,
};
pub use connection_info::{
    ConnectionDetailKind, ConnectionSecurityLevel, ConnectionSecurityWarning, ConnectionTechDetail,
    SESSION_EVENT_CONNECTION_INFO, SessionConnectionInfo,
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
pub use fmt::{
    clamp_char_boundary, format_bytes, format_bytes_into, format_duration_ms, format_rate,
    truncate_chars,
};
pub use fs::{
    atomic_write, atomic_write_with_mode, env_home_dir, expand_tilde, expand_tilde_with_home,
};
pub use glob::{glob_match_bytes, glob_match_ci};
pub use graphics::{
    DEFAULT_GRAPHICS_MEMORY_BUDGET, ImagePlacement, ImageSourceRect, InlineImageData,
    InlineImageFormat, MAX_GRAPHICS_PAYLOAD_BYTES, MAX_INLINE_IMAGE_BYTES,
    MAX_INLINE_IMAGE_DIMENSION, MAX_INLINE_PLACEMENTS, VisibleImageClip, VisibleImagePlacement,
    empty_visible_images, validate_image_dimensions,
};
pub use hex_dump::{
    HEX_DUMP_ROW_BYTES, HexDumpFormatter, HexParseError, encode_hex_lower, format_hex_row,
    hex_nibble, parse_hex_send,
};
pub use highlight::{HighlightSpan, HighlightStyle, RowHighlighter};
pub use history::{
    DEFAULT_MAX_HISTORY_ENTRIES, GhostSuggestion, GhostTextContext, HISTORY_DB_FILENAME,
    HISTORY_SYNC_SCHEMA_VERSION, HistoryDatabase, HistoryDateFilter, HistoryDedupKey,
    HistoryFilter, HistoryImportReport, HistoryMatch, HistoryMergeStats, HistoryPatternError,
    HistoryPrivacyPolicy, HistoryRecord, HistoryService, HistoryServiceConfig, HistoryStoreError,
    HistorySyncSnapshot, MAX_HISTORY_ENTRIES, MAX_SYNC_HISTORY_RECORDS, MIN_HISTORY_ENTRIES,
    NewHistoryEntry, ShellHistoryKind, compute_ghost_suggestion, next_ghost_word, search_history,
    validate_exclude_pattern,
};
pub use i18n::{
    CORE_BUNDLE_EN, CORE_BUNDLE_ZH_CN, CORE_BUNDLES, ConcurrentFluentBundle, CoreKey,
    FluentCatalogRuntime, FormatArg, FormattedMessage, I18nBatch, I18nError, I18nRegistry,
    I18nScopeId, I18nSnapshot, Locale, LocalizedText, MAX_FTL_FILE_BYTES, MAX_FTL_FILES_PER_LOCALE,
    MAX_LOCALE_META_BYTES, MessageKey, PluralCategory, TranslationBundle, current_locale,
    format_template, format_template_with_locale, global_i18n, global_i18n_arc,
    interpolate_template, set_global_locale, t, t_args, t_static, validate_template_placeholders,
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
pub use num::{
    clamp_finite, f32_to_i32_clamped, f32_to_u8_clamped, f32_to_u16_clamped, f32_to_u32_clamped,
    f32_to_usize_clamped, u64_to_i64_sat, u64_to_usize_sat, usize_to_i32_sat, usize_to_i64_sat,
    usize_to_u16_sat,
};
pub use palette::{
    AnsiPalette, BackdropMode, DARK_ACCENT_LUMINANCE_FLOOR, LIGHT_ACCENT_LUMINANCE_CEILING,
    SurfaceStyle, SystemHighContrast, ThemeColorGroup, ThemeColorSlot, ThemeColors, ThemePalette,
    ThemeTone, adapt_accent_for_tone, is_valid_theme_id, slugify_theme_id,
};
#[doc(hidden)]
pub use pawsh_i18n_macros::__define_fluent_catalog_impl;
pub use redaction::{
    REDACTED_PEM_PLACEHOLDER, REDACTED_PLACEHOLDER, RedactionCategory, RedactionPatternError,
    RedactionResult, SecretRedactor, StreamingRedactor, validate_custom_pattern,
    validate_redaction_pattern,
};
pub use session::{
    CONTROL_CANCEL_RECONNECT, CONTROL_NETWORK_CHANGED, CONTROL_SILENT_RECONNECT,
    CONTROL_SYSTEM_WAKE, CapturedPromptCommand, ConnectionState, DEFAULT_LESSCHARSET,
    DEFAULT_OUTPUT_CHANNEL_CAPACITY, DEFAULT_UTF8_LOCALE, LOCAL_TRANSPORT_ID, LocalShellConfig,
    NoticeLevel, SESSION_EVENT_RECONNECT, SessionControlEvent, SessionNotice,
    SessionReconnectUpdate, SessionTarget, TERMINAL_EVENT_CLIPBOARD_LOAD,
    TERMINAL_EVENT_NOTIFICATION, TERMINAL_EVENT_PROGRESS, TERMINAL_EVENT_PROMPT_COMMAND,
    TERMINAL_EVENT_SOURCE_ID, TerminalProtocolEvent, TransportControl, TransportPluginEvent,
    TransportStreams, Utf8LocaleEnvPlan, is_bare_utf8_locale, is_utf8_lesscharset,
    is_valid_utf8_locale, merge_wslenv_entries, plan_utf8_pty_locale_env,
};
pub use template::{
    BuiltinVar, ParsedTemplate, TemplateContext, TemplateToken, TemplateVarSpec,
    extract_interactive_vars, parse_template, render_template,
};
pub use terminal::{
    AmbiguousWidth, CellExtra, CellFlags, ClipboardLoadRequest, ClipboardTarget, CommandBlock,
    CommandBlockId, CommandBlockState, CommandBlockVisualSpan, CompactCell, CursorBlinkStyle,
    CursorShape, CursorState, HyperlinkSpec, KeyCode, KeyEventKind, KittyKeyboardFlags,
    MAX_MINIMAP_RUNS, MINIMAP_RUN_BG_ONLY, MINIMAP_RUN_BOLD, MINIMAP_RUN_DIM, MinimapBucket,
    MinimapRun, MinimapSnapshot, Modifiers, ModifyOtherKeysMode, MouseButton, MouseEventKind,
    NotificationProtocol, Osc133Marker, PackedColor, PromptMark, PromptMarkStatus, RowFlags,
    ScrollbarMode, SearchMatch, SearchMatchSnapshot, SearchQuery, SelectionPoint,
    SessionScrollMetrics, TerminalCell, TerminalInputEvent, TerminalKeyEvent, TerminalModeFlags,
    TerminalNotification, TerminalNotificationUrgency, TerminalProgress, TerminalProgressState,
    TerminalRow, TerminalSelection, TerminalSize, TerminalSnapshot, empty_prompt_marks,
    empty_visible_blocks,
};
pub use time::{
    civil_from_days, format_epoch_utc_date, format_epoch_utc_hm, unix_epoch_ms, unix_epoch_ms_from,
    unix_epoch_secs, unix_epoch_secs_from,
};
pub use transport::{SessionTransport, TransportError};
