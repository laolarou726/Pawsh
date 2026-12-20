//! All 8 curated built-in Pawsh color themes preserved verbatim from `docs/design-spec.md` §4:
//! `Pawsh Obsidian`, `Tokyo Night`, `Catppuccin Mocha`, `Catppuccin Latte`,
//! `Dracula`, `Nord`, `Rosé Pine`, and `Gruvbox Dark`.

use pawsh_core::{AnsiPalette, RgbColor, ThemeColors, ThemePalette};

/// Canonical ordering of Pawsh's 8 curated built-in themes (`docs/design-spec.md` §4).
pub const BUILTIN_THEME_IDS: [&str; 8] = [
    "pawsh-obsidian",
    "tokyo-night",
    "catppuccin-mocha",
    "catppuccin-latte",
    "dracula",
    "nord",
    "rose-pine",
    "gruvbox-dark",
];

/// Default built-in `Pawsh Obsidian` theme matching `docs/design-spec.md` §4.1 verbatim.
pub fn pawsh_obsidian() -> ThemePalette {
    ThemePalette {
        id: "pawsh-obsidian".to_string(),
        name: "Pawsh Obsidian".to_string(),
        is_light: false,
        builtin: true,
        default_window_opacity: 0.82,
        default_chrome_opacity: 0.78,
        colors: ThemeColors {
            bg: RgbColor::from_u32(0x0B0E14),
            surface: RgbColor::from_u32(0x111621),
            elevated: RgbColor::from_u32(0x1A2130),
            border: RgbColor::from_u32(0x2A3449),
            text: RgbColor::from_u32(0xE6EDF7),
            text_muted: RgbColor::from_u32(0x8492AA),
            accent: RgbColor::from_u32(0x60A5FA),
            success: RgbColor::from_u32(0x34D399),
            warning: RgbColor::from_u32(0xFBBF24),
            danger: RgbColor::from_u32(0xF87171),
            term_bg: RgbColor::from_u32(0x0B0E14),
            term_fg: RgbColor::from_u32(0xE6EDF7),
            cursor: RgbColor::from_u32(0x60A5FA),
            cursor_text: RgbColor::from_u32(0x0B0E14),
            selection_bg: RgbColor::from_u32(0x263B5E),
            selection_fg: RgbColor::from_u32(0xE6EDF7),
        },
        ansi: AnsiPalette {
            black: RgbColor::from_u32(0x161B26),
            red: RgbColor::from_u32(0xF87171),
            green: RgbColor::from_u32(0x34D399),
            yellow: RgbColor::from_u32(0xFBBF24),
            blue: RgbColor::from_u32(0x60A5FA),
            magenta: RgbColor::from_u32(0xC084FC),
            cyan: RgbColor::from_u32(0x22D3EE),
            white: RgbColor::from_u32(0xCBD5E1),
            bright_black: RgbColor::from_u32(0x4B5972),
            bright_red: RgbColor::from_u32(0xFCA5A5),
            bright_green: RgbColor::from_u32(0x6EE7B7),
            bright_yellow: RgbColor::from_u32(0xFDE68A),
            bright_blue: RgbColor::from_u32(0x93C5FD),
            bright_magenta: RgbColor::from_u32(0xD8B4FE),
            bright_cyan: RgbColor::from_u32(0x67E8F9),
            bright_white: RgbColor::from_u32(0xF8FAFC),
        },
    }
}

/// Built-in `Tokyo Night` theme matching `docs/design-spec.md` §4.2 verbatim.
pub fn tokyo_night() -> ThemePalette {
    ThemePalette {
        id: "tokyo-night".to_string(),
        name: "Tokyo Night".to_string(),
        is_light: false,
        builtin: true,
        default_window_opacity: 0.84,
        default_chrome_opacity: 0.80,
        colors: ThemeColors {
            bg: RgbColor::from_u32(0x1A1B26),
            surface: RgbColor::from_u32(0x16161E),
            elevated: RgbColor::from_u32(0x24283B),
            border: RgbColor::from_u32(0x3B4261),
            text: RgbColor::from_u32(0xC0CAF5),
            text_muted: RgbColor::from_u32(0x787C99),
            accent: RgbColor::from_u32(0x7AA2F7),
            success: RgbColor::from_u32(0x9ECE6A),
            warning: RgbColor::from_u32(0xE0AF68),
            danger: RgbColor::from_u32(0xF7768E),
            term_bg: RgbColor::from_u32(0x1A1B26),
            term_fg: RgbColor::from_u32(0xC0CAF5),
            cursor: RgbColor::from_u32(0xC0CAF5),
            cursor_text: RgbColor::from_u32(0x1A1B26),
            selection_bg: RgbColor::from_u32(0x283457),
            selection_fg: RgbColor::from_u32(0xC0CAF5),
        },
        ansi: AnsiPalette {
            black: RgbColor::from_u32(0x15161E),
            red: RgbColor::from_u32(0xF7768E),
            green: RgbColor::from_u32(0x9ECE6A),
            yellow: RgbColor::from_u32(0xE0AF68),
            blue: RgbColor::from_u32(0x7AA2F7),
            magenta: RgbColor::from_u32(0xBB9AF7),
            cyan: RgbColor::from_u32(0x7DCFFF),
            white: RgbColor::from_u32(0xA9B1D6),
            bright_black: RgbColor::from_u32(0x414868),
            bright_red: RgbColor::from_u32(0xFF899D),
            bright_green: RgbColor::from_u32(0x9FE044),
            bright_yellow: RgbColor::from_u32(0xFABA4A),
            bright_blue: RgbColor::from_u32(0x8DB0FF),
            bright_magenta: RgbColor::from_u32(0xC7A9FF),
            bright_cyan: RgbColor::from_u32(0xA4DAFF),
            bright_white: RgbColor::from_u32(0xC0CAF5),
        },
    }
}

/// Built-in `Catppuccin Mocha` theme matching `docs/design-spec.md` §4.3 verbatim.
pub fn catppuccin_mocha() -> ThemePalette {
    ThemePalette {
        id: "catppuccin-mocha".to_string(),
        name: "Catppuccin Mocha".to_string(),
        is_light: false,
        builtin: true,
        default_window_opacity: 0.84,
        default_chrome_opacity: 0.80,
        colors: ThemeColors {
            bg: RgbColor::from_u32(0x1E1E2E),
            surface: RgbColor::from_u32(0x181825),
            elevated: RgbColor::from_u32(0x313244),
            border: RgbColor::from_u32(0x45475A),
            text: RgbColor::from_u32(0xCDD6F4),
            text_muted: RgbColor::from_u32(0xA6ADC8),
            accent: RgbColor::from_u32(0xCBA6F7),
            success: RgbColor::from_u32(0xA6E3A1),
            warning: RgbColor::from_u32(0xF9E2AF),
            danger: RgbColor::from_u32(0xF38BA8),
            term_bg: RgbColor::from_u32(0x1E1E2E),
            term_fg: RgbColor::from_u32(0xCDD6F4),
            cursor: RgbColor::from_u32(0xF5E0DC),
            cursor_text: RgbColor::from_u32(0x1E1E2E),
            selection_bg: RgbColor::from_u32(0x45475A),
            selection_fg: RgbColor::from_u32(0xCDD6F4),
        },
        ansi: AnsiPalette {
            black: RgbColor::from_u32(0x45475A),
            red: RgbColor::from_u32(0xF38BA8),
            green: RgbColor::from_u32(0xA6E3A1),
            yellow: RgbColor::from_u32(0xF9E2AF),
            blue: RgbColor::from_u32(0x89B4FA),
            magenta: RgbColor::from_u32(0xF5C2E7),
            cyan: RgbColor::from_u32(0x94E2D5),
            white: RgbColor::from_u32(0xBAC2DE),
            bright_black: RgbColor::from_u32(0x585B70),
            bright_red: RgbColor::from_u32(0xF38BA8),
            bright_green: RgbColor::from_u32(0xA6E3A1),
            bright_yellow: RgbColor::from_u32(0xF9E2AF),
            bright_blue: RgbColor::from_u32(0x89B4FA),
            bright_magenta: RgbColor::from_u32(0xF5C2E7),
            bright_cyan: RgbColor::from_u32(0x94E2D5),
            bright_white: RgbColor::from_u32(0xCDD6F4),
        },
    }
}

/// Built-in `Catppuccin Latte` light acrylic theme matching `docs/design-spec.md` §4.4 verbatim.
pub fn catppuccin_latte() -> ThemePalette {
    ThemePalette {
        id: "catppuccin-latte".to_string(),
        name: "Catppuccin Latte".to_string(),
        is_light: true,
        builtin: true,
        default_window_opacity: 0.88,
        default_chrome_opacity: 0.86,
        colors: ThemeColors {
            bg: RgbColor::from_u32(0xEFF1F5),
            surface: RgbColor::from_u32(0xE6E9EF),
            elevated: RgbColor::from_u32(0xF7F8FB),
            border: RgbColor::from_u32(0xBCC0CC),
            text: RgbColor::from_u32(0x4C4F69),
            text_muted: RgbColor::from_u32(0x6C6F85),
            accent: RgbColor::from_u32(0x8839EF),
            success: RgbColor::from_u32(0x40A02B),
            warning: RgbColor::from_u32(0xDF8E1D),
            danger: RgbColor::from_u32(0xD20F39),
            term_bg: RgbColor::from_u32(0xEFF1F5),
            term_fg: RgbColor::from_u32(0x4C4F69),
            cursor: RgbColor::from_u32(0xDC8A78),
            cursor_text: RgbColor::from_u32(0xEFF1F5),
            selection_bg: RgbColor::from_u32(0xCCD0DA),
            selection_fg: RgbColor::from_u32(0x4C4F69),
        },
        ansi: AnsiPalette {
            black: RgbColor::from_u32(0x5C5F77),
            red: RgbColor::from_u32(0xD20F39),
            green: RgbColor::from_u32(0x40A02B),
            yellow: RgbColor::from_u32(0xDF8E1D),
            blue: RgbColor::from_u32(0x1E66F5),
            magenta: RgbColor::from_u32(0xEA76CB),
            cyan: RgbColor::from_u32(0x179299),
            white: RgbColor::from_u32(0xACB0BE),
            bright_black: RgbColor::from_u32(0x6C6F85),
            bright_red: RgbColor::from_u32(0xD20F39),
            bright_green: RgbColor::from_u32(0x40A02B),
            bright_yellow: RgbColor::from_u32(0xDF8E1D),
            bright_blue: RgbColor::from_u32(0x1E66F5),
            bright_magenta: RgbColor::from_u32(0xEA76CB),
            bright_cyan: RgbColor::from_u32(0x179299),
            bright_white: RgbColor::from_u32(0xBCC0CC),
        },
    }
}

/// Built-in `Dracula` theme matching `docs/design-spec.md` §4.5 verbatim.
pub fn dracula() -> ThemePalette {
    ThemePalette {
        id: "dracula".to_string(),
        name: "Dracula".to_string(),
        is_light: false,
        builtin: true,
        default_window_opacity: 0.84,
        default_chrome_opacity: 0.80,
        colors: ThemeColors {
            bg: RgbColor::from_u32(0x282A36),
            surface: RgbColor::from_u32(0x21222C),
            elevated: RgbColor::from_u32(0x343746),
            border: RgbColor::from_u32(0x44475A),
            text: RgbColor::from_u32(0xF8F8F2),
            text_muted: RgbColor::from_u32(0x8B94B8),
            accent: RgbColor::from_u32(0xBD93F9),
            success: RgbColor::from_u32(0x50FA7B),
            warning: RgbColor::from_u32(0xFFB86C),
            danger: RgbColor::from_u32(0xFF5555),
            term_bg: RgbColor::from_u32(0x282A36),
            term_fg: RgbColor::from_u32(0xF8F8F2),
            cursor: RgbColor::from_u32(0xF8F8F2),
            cursor_text: RgbColor::from_u32(0x282A36),
            selection_bg: RgbColor::from_u32(0x44475A),
            selection_fg: RgbColor::from_u32(0xF8F8F2),
        },
        ansi: AnsiPalette {
            black: RgbColor::from_u32(0x21222C),
            red: RgbColor::from_u32(0xFF5555),
            green: RgbColor::from_u32(0x50FA7B),
            yellow: RgbColor::from_u32(0xF1FA8C),
            blue: RgbColor::from_u32(0xBD93F9),
            magenta: RgbColor::from_u32(0xFF79C6),
            cyan: RgbColor::from_u32(0x8BE9FD),
            white: RgbColor::from_u32(0xF8F8F2),
            bright_black: RgbColor::from_u32(0x6272A4),
            bright_red: RgbColor::from_u32(0xFF6E6E),
            bright_green: RgbColor::from_u32(0x69FF94),
            bright_yellow: RgbColor::from_u32(0xFFFFA5),
            bright_blue: RgbColor::from_u32(0xD6ACFF),
            bright_magenta: RgbColor::from_u32(0xFF92DF),
            bright_cyan: RgbColor::from_u32(0xA4FFFF),
            bright_white: RgbColor::from_u32(0xFFFFFF),
        },
    }
}

/// Built-in `Nord` theme matching `docs/design-spec.md` §4.6 verbatim.
pub fn nord() -> ThemePalette {
    ThemePalette {
        id: "nord".to_string(),
        name: "Nord".to_string(),
        is_light: false,
        builtin: true,
        default_window_opacity: 0.84,
        default_chrome_opacity: 0.80,
        colors: ThemeColors {
            bg: RgbColor::from_u32(0x2E3440),
            surface: RgbColor::from_u32(0x272C36),
            elevated: RgbColor::from_u32(0x3B4252),
            border: RgbColor::from_u32(0x4C566A),
            text: RgbColor::from_u32(0xECEFF4),
            text_muted: RgbColor::from_u32(0x9AA5B8),
            accent: RgbColor::from_u32(0x88C0D0),
            success: RgbColor::from_u32(0xA3BE8C),
            warning: RgbColor::from_u32(0xEBCB8B),
            danger: RgbColor::from_u32(0xBF616A),
            term_bg: RgbColor::from_u32(0x2E3440),
            term_fg: RgbColor::from_u32(0xD8DEE9),
            cursor: RgbColor::from_u32(0xD8DEE9),
            cursor_text: RgbColor::from_u32(0x2E3440),
            selection_bg: RgbColor::from_u32(0x434C5E),
            selection_fg: RgbColor::from_u32(0xD8DEE9),
        },
        ansi: AnsiPalette {
            black: RgbColor::from_u32(0x3B4252),
            red: RgbColor::from_u32(0xBF616A),
            green: RgbColor::from_u32(0xA3BE8C),
            yellow: RgbColor::from_u32(0xEBCB8B),
            blue: RgbColor::from_u32(0x81A1C1),
            magenta: RgbColor::from_u32(0xB48EAD),
            cyan: RgbColor::from_u32(0x88C0D0),
            white: RgbColor::from_u32(0xE5E9F0),
            bright_black: RgbColor::from_u32(0x4C566A),
            bright_red: RgbColor::from_u32(0xBF616A),
            bright_green: RgbColor::from_u32(0xA3BE8C),
            bright_yellow: RgbColor::from_u32(0xEBCB8B),
            bright_blue: RgbColor::from_u32(0x81A1C1),
            bright_magenta: RgbColor::from_u32(0xB48EAD),
            bright_cyan: RgbColor::from_u32(0x8FBCBB),
            bright_white: RgbColor::from_u32(0xECEFF4),
        },
    }
}

/// Built-in `Rosé Pine` theme matching `docs/design-spec.md` §4.7 verbatim.
pub fn rose_pine() -> ThemePalette {
    ThemePalette {
        id: "rose-pine".to_string(),
        name: "Rosé Pine".to_string(),
        is_light: false,
        builtin: true,
        default_window_opacity: 0.84,
        default_chrome_opacity: 0.80,
        colors: ThemeColors {
            bg: RgbColor::from_u32(0x191724),
            surface: RgbColor::from_u32(0x1F1D2E),
            elevated: RgbColor::from_u32(0x26233A),
            border: RgbColor::from_u32(0x403D52),
            text: RgbColor::from_u32(0xE0DEF4),
            text_muted: RgbColor::from_u32(0x908CAA),
            accent: RgbColor::from_u32(0xEBBCBA),
            success: RgbColor::from_u32(0x9CCFD8),
            warning: RgbColor::from_u32(0xF6C177),
            danger: RgbColor::from_u32(0xEB6F92),
            term_bg: RgbColor::from_u32(0x191724),
            term_fg: RgbColor::from_u32(0xE0DEF4),
            cursor: RgbColor::from_u32(0xEBBCBA),
            cursor_text: RgbColor::from_u32(0x191724),
            selection_bg: RgbColor::from_u32(0x403D52),
            selection_fg: RgbColor::from_u32(0xE0DEF4),
        },
        ansi: AnsiPalette {
            black: RgbColor::from_u32(0x26233A),
            red: RgbColor::from_u32(0xEB6F92),
            green: RgbColor::from_u32(0x31748F),
            yellow: RgbColor::from_u32(0xF6C177),
            blue: RgbColor::from_u32(0x9CCFD8),
            magenta: RgbColor::from_u32(0xC4A7E7),
            cyan: RgbColor::from_u32(0xEBBCBA),
            white: RgbColor::from_u32(0xE0DEF4),
            bright_black: RgbColor::from_u32(0x6E6A86),
            bright_red: RgbColor::from_u32(0xEB6F92),
            bright_green: RgbColor::from_u32(0x31748F),
            bright_yellow: RgbColor::from_u32(0xF6C177),
            bright_blue: RgbColor::from_u32(0x9CCFD8),
            bright_magenta: RgbColor::from_u32(0xC4A7E7),
            bright_cyan: RgbColor::from_u32(0xEBBCBA),
            bright_white: RgbColor::from_u32(0xE0DEF4),
        },
    }
}

/// Built-in `Gruvbox Dark` theme matching `docs/design-spec.md` §4.8 verbatim.
pub fn gruvbox_dark() -> ThemePalette {
    ThemePalette {
        id: "gruvbox-dark".to_string(),
        name: "Gruvbox Dark".to_string(),
        is_light: false,
        builtin: true,
        default_window_opacity: 0.85,
        default_chrome_opacity: 0.82,
        colors: ThemeColors {
            bg: RgbColor::from_u32(0x282828),
            surface: RgbColor::from_u32(0x1D2021),
            elevated: RgbColor::from_u32(0x3C3836),
            border: RgbColor::from_u32(0x504945),
            text: RgbColor::from_u32(0xEBDBB2),
            text_muted: RgbColor::from_u32(0xA89984),
            accent: RgbColor::from_u32(0xFE8019),
            success: RgbColor::from_u32(0xB8BB26),
            warning: RgbColor::from_u32(0xFABD2F),
            danger: RgbColor::from_u32(0xFB4934),
            term_bg: RgbColor::from_u32(0x282828),
            term_fg: RgbColor::from_u32(0xEBDBB2),
            cursor: RgbColor::from_u32(0xEBDBB2),
            cursor_text: RgbColor::from_u32(0x282828),
            selection_bg: RgbColor::from_u32(0x504945),
            selection_fg: RgbColor::from_u32(0xEBDBB2),
        },
        ansi: AnsiPalette {
            black: RgbColor::from_u32(0x282828),
            red: RgbColor::from_u32(0xCC241D),
            green: RgbColor::from_u32(0x98971A),
            yellow: RgbColor::from_u32(0xD79921),
            blue: RgbColor::from_u32(0x458588),
            magenta: RgbColor::from_u32(0xB16286),
            cyan: RgbColor::from_u32(0x689D6A),
            white: RgbColor::from_u32(0xA89984),
            bright_black: RgbColor::from_u32(0x928374),
            bright_red: RgbColor::from_u32(0xFB4934),
            bright_green: RgbColor::from_u32(0xB8BB26),
            bright_yellow: RgbColor::from_u32(0xFABD2F),
            bright_blue: RgbColor::from_u32(0x83A598),
            bright_magenta: RgbColor::from_u32(0xD3869B),
            bright_cyan: RgbColor::from_u32(0x8EC07C),
            bright_white: RgbColor::from_u32(0xEBDBB2),
        },
    }
}

/// Returns all 8 curated built-in themes in canonical display order.
pub fn all_builtins() -> Vec<ThemePalette> {
    vec![
        pawsh_obsidian(),
        tokyo_night(),
        catppuccin_mocha(),
        catppuccin_latte(),
        dracula(),
        nord(),
        rose_pine(),
        gruvbox_dark(),
    ]
}

/// Returns the pristine built-in definition for `id`, if `id` is a built-in theme.
pub fn builtin_theme(id: &str) -> Option<ThemePalette> {
    match id {
        "pawsh-obsidian" => Some(pawsh_obsidian()),
        "tokyo-night" => Some(tokyo_night()),
        "catppuccin-mocha" => Some(catppuccin_mocha()),
        "catppuccin-latte" => Some(catppuccin_latte()),
        "dracula" => Some(dracula()),
        "nord" => Some(nord()),
        "rose-pine" => Some(rose_pine()),
        "gruvbox-dark" => Some(gruvbox_dark()),
        _ => None,
    }
}

/// Returns `true` if `id` corresponds to one of the 8 built-in curated themes.
pub fn is_builtin_id(id: &str) -> bool {
    BUILTIN_THEME_IDS.contains(&id)
}
