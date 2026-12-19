//! Configuration store, theme palette definitions, built-in theme registry,
//! acrylic/vibrancy settings, terminal preferences, and saved SSH host catalog.

pub mod model;
pub mod registry;
pub mod store;

pub use model::{
    AcrylicSettings, AnsiPalette, AppConfig, BackdropMode, CursorStyle, SshHostConfig,
    TerminalSettings, Theme, ThemeColorGroup, ThemeColorSlot, ThemeColors, WcagLevel,
    best_contrast_text, contrast_ratio, default_font_fallbacks, default_font_family,
    format_hex_color, hsl_to_rgb, is_valid_theme_id, meets_wcag_aa, meets_wcag_aaa,
    parse_hex_color, relative_luminance, rgb_to_hsl, slugify_theme_id, wcag_contrast_level,
};
pub use registry::{BUILTIN_THEME_IDS, ThemeError, ThemeRegistry};
pub use store::{ConfigError, ConfigStore};
