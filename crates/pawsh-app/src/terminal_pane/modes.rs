//! Vi / Copy Mode and Quick Select / Hints Mode helpers, shortcut matching,
//! cursor projection, and bilingual (`en` + `zh-CN`) status HUD copy.

use pawsh_core::{KeyCode, Locale, Modifiers, TerminalSnapshot};
use pawsh_term::{
    HintCategory, HintMatch, LinkTarget, ViModeState, ViSelectionMode, parse_file_path_target,
};

/// Returns `true` for the built-in Vi / Copy Mode toggle chord (`Ctrl+Shift+Space` / `Cmd+Shift+Space`).
#[inline]
#[must_use]
pub fn is_vi_mode_toggle_shortcut(code: KeyCode, mods: Modifiers) -> bool {
    if code != KeyCode::Char(' ')
        || !mods.contains(Modifiers::SHIFT)
        || mods.contains(Modifiers::ALT)
    {
        return false;
    }
    mods.contains(Modifiers::CTRL) || mods.contains(Modifiers::SUPER)
}

/// Returns `true` for the built-in Quick Select / Hints Mode toggle chord (`Ctrl+Shift+O` / `Cmd+Shift+O`).
#[inline]
#[must_use]
pub fn is_hints_mode_toggle_shortcut(code: KeyCode, mods: Modifiers) -> bool {
    let is_o = matches!(code, KeyCode::Char('o' | 'O'));
    if !is_o || !mods.contains(Modifiers::SHIFT) || mods.contains(Modifiers::ALT) {
        return false;
    }
    mods.contains(Modifiers::CTRL) || mods.contains(Modifiers::SUPER)
}

/// Projects the engine's logical Vi cursor (`line <= 0` in scrollback, `0..rows` live) into
/// visible viewport coordinates `(col, row)`, returning `None` if scrolled outside the viewport.
#[must_use]
pub fn vi_cursor_viewport_pos(
    state: &ViModeState,
    snapshot: &TerminalSnapshot,
) -> Option<(usize, usize)> {
    if !state.active {
        return None;
    }
    let cols = snapshot.size.cols as usize;
    let rows = snapshot.size.rows as usize;
    if cols == 0 || rows == 0 {
        return None;
    }
    let viewport_row = state.cursor.line + snapshot.display_offset as i32;
    if viewport_row < 0 || viewport_row >= rows as i32 {
        return None;
    }
    Some((state.cursor.col.min(cols - 1), viewport_row as usize))
}

/// Returns the canonical status-pill label for the current Vi selection mode.
#[must_use]
pub const fn vi_mode_pill_label(mode: ViSelectionMode) -> &'static str {
    match mode {
        ViSelectionMode::None => "-- VI --",
        ViSelectionMode::Char => "-- VISUAL --",
        ViSelectionMode::Line => "-- VISUAL LINE --",
        ViSelectionMode::Block => "-- VISUAL BLOCK --",
    }
}

/// Returns the bilingual key-legend caption for Vi / Copy Mode.
#[must_use]
pub const fn vi_mode_help_text(locale: Locale) -> &'static str {
    match locale {
        Locale::ZhCn => "hjkl 移动 · v/V/Ctrl+v 选择 · / 搜索 · y 复制 · Esc/q 退出",
        Locale::En => "hjkl move · v/V/Ctrl+v select · / search · y yank · Esc/q exit",
    }
}

/// Returns the bilingual status-pill label & instructions for Quick Select / Hints Mode.
#[must_use]
pub const fn hints_mode_copy(locale: Locale) -> (&'static str, &'static str) {
    match locale {
        Locale::ZhCn => ("快速选择", "输入标签复制 · Shift+标签打开链接 · Esc 退出"),
        Locale::En => (
            "HINTS",
            "Type label to copy · Shift+label to open · Esc cancel",
        ),
    }
}

/// Returns the bilingual OSC 52 clipboard-read confirmation banner copy.
#[derive(Clone, Copy, Debug)]
pub struct Osc52PromptCopy {
    pub title: &'static str,
    pub subtitle: &'static str,
    pub allow_once: &'static str,
    pub deny: &'static str,
}

#[must_use]
pub const fn osc52_prompt_copy(locale: Locale) -> Osc52PromptCopy {
    match locale {
        Locale::ZhCn => Osc52PromptCopy {
            title: "终端应用请求读取剪贴板",
            subtitle: "当前终端中的程序通过 OSC 52 请求读取您的系统剪贴板内容。",
            allow_once: "允许一次",
            deny: "拒绝",
        },
        Locale::En => Osc52PromptCopy {
            title: "Application requested clipboard read",
            subtitle: "A terminal program asked to read your system clipboard via OSC 52.",
            allow_once: "Allow Once",
            deny: "Deny",
        },
    }
}

/// Converts a quick-select [`HintMatch`] into an openable [`LinkTarget`] when it represents
/// a URL or local file path (`Shift` + hint opens links/paths).
#[must_use]
pub fn hint_match_to_openable_target(hint: &HintMatch) -> Option<LinkTarget> {
    match hint.category {
        HintCategory::Url => Some(LinkTarget::Url(hint.text.clone())),
        HintCategory::FilePath => {
            if let Some((path, line, col)) = parse_file_path_target(&hint.text) {
                Some(LinkTarget::FilePath { path, line, col })
            } else {
                Some(LinkTarget::FilePath {
                    path: hint.text.clone(),
                    line: None,
                    col: None,
                })
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{SelectionPoint, TerminalSize};
    use pawsh_term::ViSearchDirection;

    #[test]
    fn toggle_shortcuts_match_ctrl_shift_and_super_shift_without_alt() {
        assert!(is_vi_mode_toggle_shortcut(
            KeyCode::Char(' '),
            Modifiers::CTRL | Modifiers::SHIFT
        ));
        assert!(is_vi_mode_toggle_shortcut(
            KeyCode::Char(' '),
            Modifiers::SUPER | Modifiers::SHIFT
        ));
        assert!(!is_vi_mode_toggle_shortcut(
            KeyCode::Char(' '),
            Modifiers::CTRL
        ));
        assert!(!is_vi_mode_toggle_shortcut(
            KeyCode::Char(' '),
            Modifiers::CTRL | Modifiers::SHIFT | Modifiers::ALT
        ));

        assert!(is_hints_mode_toggle_shortcut(
            KeyCode::Char('o'),
            Modifiers::CTRL | Modifiers::SHIFT
        ));
        assert!(is_hints_mode_toggle_shortcut(
            KeyCode::Char('O'),
            Modifiers::SUPER | Modifiers::SHIFT
        ));
        assert!(!is_hints_mode_toggle_shortcut(
            KeyCode::Char('o'),
            Modifiers::CTRL
        ));
    }

    #[test]
    fn vi_cursor_projects_scrollback_coordinates_accurately() {
        let mut snap = TerminalSnapshot::blank(TerminalSize::new(80, 24));
        snap.display_offset = 10;

        let state = ViModeState {
            active: true,
            cursor: SelectionPoint { line: -5, col: 12 },
            selection_mode: ViSelectionMode::Char,
            search_input_active: false,
            search_direction: ViSearchDirection::Forward,
            search_query: String::new(),
            count_prefix: None,
        };
        assert_eq!(vi_cursor_viewport_pos(&state, &snap), Some((12, 5)));

        let offscreen = ViModeState {
            cursor: SelectionPoint { line: -15, col: 0 },
            ..state
        };
        assert_eq!(vi_cursor_viewport_pos(&offscreen, &snap), None);
    }

    #[test]
    fn hint_match_converts_urls_and_file_paths_to_openable_link_targets() {
        let url_hint = HintMatch {
            label: "a".to_string(),
            category: HintCategory::Url,
            row: 0,
            start_col: 0,
            end_col: 18,
            text: "https://pawsh.dev/".to_string(),
        };
        assert_eq!(
            hint_match_to_openable_target(&url_hint),
            Some(LinkTarget::Url("https://pawsh.dev/".to_string()))
        );

        let file_hint = HintMatch {
            label: "s".to_string(),
            category: HintCategory::FilePath,
            row: 1,
            start_col: 0,
            end_col: 16,
            text: "src/main.rs:12:4".to_string(),
        };
        assert_eq!(
            hint_match_to_openable_target(&file_hint),
            Some(LinkTarget::FilePath {
                path: "src/main.rs".to_string(),
                line: Some(12),
                col: Some(4),
            })
        );

        let sha_hint = HintMatch {
            label: "d".to_string(),
            category: HintCategory::GitSha,
            row: 2,
            start_col: 0,
            end_col: 7,
            text: "9e4f300".to_string(),
        };
        assert_eq!(hint_match_to_openable_target(&sha_hint), None);
    }
}
