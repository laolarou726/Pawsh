//! High-performance VT/ANSI terminal emulation engine, bounded local PTY transport,
//! GPUI-free background session worker, non-blocking observers, transcript exporters,
//! and asciinema v2 primitives.

pub mod asciinema;
pub mod bidi;
pub mod engine;
pub mod export;
pub mod observers;
pub mod profiles;
pub mod pty;
pub mod shell_integration;
pub mod terminfo;
pub mod transfer;
pub mod worker;

pub use asciinema::{
    ASCIINEMA_V2_VERSION, AsciinemaError, AsciinemaEvent, AsciinemaEventKind, AsciinemaHeader,
    AsciinemaRecording, AsciinemaTheme, AsciinemaWriter, decode_cast, encode_cast,
    format_event_line, parse_event_line, parse_header_line,
};
pub use bidi::{
    BidiCellMapping, compute_visual_column_map, reorder_row_cells_visual, row_contains_rtl,
};
pub use engine::{
    AnimationPlaybackState, ClickCursorMove, DEFAULT_FRAME_GAP_MS, DEFAULT_HINT_ALPHABET,
    DEFAULT_MAX_HINTS, DEFAULT_SCROLLBACK_LINES, DEFAULT_SYNC_UPDATE_TIMEOUT, DecodedSixel,
    DetectedLink, EXTRACT_SLICE_ROWS, ExtraMouseModes, GraphicsError, HintCategories, HintCategory,
    HintInputOutcome, HintMatch, HintScanConfig, HintSession, ITerm2Dimension, ITerm2FileArgs,
    InlineGraphicsStore, KITTY_DIACRITICS, KITTY_TEMP_PATH_MARKER, LinkTarget,
    MAX_ANIMATION_FRAMES_PER_IMAGE, MAX_CLICK_CURSOR_STEPS, MAX_COMMAND_BLOCKS,
    MAX_MINIMAP_BUCKETS, MAX_SEARCH_MATCHES, ParsedPlaceholderCell, PlaceholderCellInput,
    PromptJumpOutcome, PromptSnapshot, SEARCH_PAGE_LINES, SearchIndex, SelectOutputOutcome,
    TerminalEngine, TextPage, UNICODE_PLACEHOLDER_CHAR, ViKeyOutcome, ViModeState, ViMotionKind,
    ViSearchDirection, ViSelectionMode, VirtualPlacement, char_display_width,
    decode_base64_bounded, decode_bmp, decode_png, decode_sixel, decompress_zlib_bounded,
    diacritic_to_index, encode_input_with_extra_mouse_modes, encode_input_with_mouse_mode,
    encode_input_with_protocols, encode_key_event, generate_hint_labels, index_to_diacritic,
    is_ambiguous_wide_char, is_interactive_remote_command, is_interactive_subshell_command,
    link_at_cell, load_kitty_medium_payload, nearest_match_index, parse_file_path_target,
    parse_iterm2_file_payload, parse_placeholder_cell, scan_row_links, scan_viewport_hints,
    scan_viewport_links,
};
pub use export::{ExportFormat, ExportOptions, ExportScope, export_engine_transcript};
pub use observers::{
    DEFAULT_OBSERVER_CAPACITY, MAX_OBSERVER_CAPACITY, MIN_OBSERVER_CAPACITY, ObservedLine,
    ObservedRawOutput, ObserverHub, ObserverId, ObserverSubscription,
};
pub use profiles::{
    LocalProfileCatalog, LocalProfileKind, LocalProfileSource, LocalTerminalProfile,
    VisualStudioInstance, WindowsDiscoveryContext, cached_local_profiles,
    detect_windows_fallback_profiles, discover_local_profiles, discover_local_profiles_async,
    discover_local_profiles_fast, discover_local_profiles_fast_async, expand_windows_env_vars,
    find_windows_terminal_settings_path, invalidate_local_profiles_cache,
    parse_windows_terminal_settings, refresh_local_profiles, refresh_local_profiles_async,
    split_windows_commandline, strip_jsonc,
};
pub use pty::{LocalPtyTransport, foreground_process_names_for_pids};
pub use shell_integration::{
    LEGACY_BLOCK_BEGIN, LEGACY_BLOCK_END, LegacyBlockRemoval, LegacyRcFileResult, LegacyRcMatch,
    LegacyRcRemovalReport, LegacyRcRemovalStatus, LegacyRcScanReport, MaterializedBundle,
    PAWSH_DISABLE_SHELL_INTEGRATION_ENV, PAWSH_SHELL_INTEGRATION_ENV, RcCandidate, RcFileShell,
    RcMigrationEnv, ShellInjectionPlan, SupportedShell, bundle_content_hash,
    default_runtime_base_dir, discover_rc_candidates, ensure_bundle_materialized,
    escape_pwsh_single_quoted, plan_shell_injection, remove_legacy_rc_patches,
    remove_pawsh_managed_blocks, scan_legacy_rc_patches,
};
pub use terminfo::{
    PAWSH_TERMINFO_SOURCE, ParsedTerminfoSummary, TERMINFO_EXT_MAGIC, TERMINFO_LEGACY_MAGIC,
    compile_pawsh_terminfo_binary, compose_terminfo_dirs, ensure_pawsh_terminfo_installed,
    parse_compiled_terminfo,
};
pub use worker::{
    DEFAULT_COMMAND_CHANNEL_CAPACITY, MAX_PENDING_COMMAND_BYTES, MAX_WRITE_CHUNK_BYTES,
    SessionWorkerHandle, WorkerConfig, poll_foreground_process_names,
};
