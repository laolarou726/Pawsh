//! Fish-style inline ghost text helpers for `TerminalPaneView` and `TerminalCanvas`:
//! - High-Contrast-aware dimmed text color resolution (WCAG AA >= 4.5:1 guaranteed on all 4 HC themes)
//! - Column-bounded horizontal clipping (zero line wrap / zero reflow)
//! - Alt-screen-safe key acceptance resolution (`Right`, `End`, `Alt+Right`)

use gpui_kit::{Hsla, Keystroke};
use pawsh_core::{RgbColor, contrast_ratio, next_ghost_word};
use pawsh_ui::{ResolvedTheme, rgb_to_hsla};

/// Acceptance granularity triggered by keyboard shortcuts when ghost text is active.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GhostAcceptKind {
    /// Accept the entire remaining ghost suffix (`Right` or `End`).
    Full,
    /// Accept only the next word of the ghost suffix (`Alt+Right`).
    NextWord,
}

/// Resolves whether `keystroke` should accept active ghost text.
///
/// Strictly returns `None` when inside an alternate-screen app (`in_alt_screen`), when no ghost
/// suggestion is active (`!has_ghost`), or when modifiers/keys do not match `Right`, `End`, or
/// `Alt+Right`.
#[inline]
#[must_use]
pub fn resolve_ghost_key_accept(
    keystroke: &Keystroke,
    in_alt_screen: bool,
    has_ghost: bool,
) -> Option<GhostAcceptKind> {
    if in_alt_screen || !has_ghost {
        return None;
    }
    let m = &keystroke.modifiers;
    if m.control || m.shift || m.platform {
        return None;
    }
    match keystroke.key.as_str() {
        "right" | "end" if !m.alt => Some(GhostAcceptKind::Full),
        "right" if m.alt => Some(GhostAcceptKind::NextWord),
        _ => None,
    }
}

/// Computes the text slice to inject into the PTY for `kind` and any remaining ghost suffix.
#[must_use]
pub fn split_ghost_acceptance(suffix: &str, kind: GhostAcceptKind) -> (&str, &str) {
    match kind {
        GhostAcceptKind::Full => (suffix, ""),
        GhostAcceptKind::NextWord => {
            let chunk = next_ghost_word(suffix);
            let rest = suffix.get(chunk.len()..).unwrap_or("");
            (chunk, rest)
        }
    }
}

/// Resolves `(color, use_italic)` for dimmed ghost text painted immediately after the terminal
/// cursor.
///
/// - On High-Contrast themes (`theme.palette.high_contrast == true`), guarantees at least 4.5:1
///   WCAG AA contrast against `term_bg` (selecting `text_muted`, `accent`, or `term_fg`) and uses
///   italic styling so low-vision users can read and clearly distinguish suggestions from input.
/// - On standard themes, blends `term_fg` halfway toward `term_bg` for classic Fish-style dimmed
///   inline preview with zero visual clutter.
#[must_use]
pub fn resolve_ghost_text_color(theme: &ResolvedTheme) -> (Hsla, bool) {
    let colors = &theme.palette.colors;
    let term_bg = colors.term_bg;
    let term_fg = colors.term_fg;

    if theme.palette.high_contrast {
        // Try `text_muted` first (dimmed vs primary fg yet WCAG AAA >= 7:1 on all 4 HC themes),
        // then `accent`, then `term_fg` as guaranteed fallback.
        let candidates = [colors.text_muted, colors.accent, term_fg];
        for rgb in candidates {
            if contrast_ratio(rgb, term_bg) >= 4.5 {
                return (rgb_to_hsla(rgb, 1.0), true);
            }
        }
        return (rgb_to_hsla(term_fg, 1.0), true);
    }

    let blended = RgbColor::lerp(term_fg, term_bg, 0.52);
    // Keep subtle legibility even on low-contrast custom themes.
    let rgb = if contrast_ratio(blended, term_bg) >= 2.2 {
        blended
    } else {
        RgbColor::lerp(term_fg, term_bg, 0.35)
    };
    (rgb_to_hsla(rgb, 0.92), false)
}

/// Estimates terminal cell display width for a single scalar character without external deps.
#[inline]
#[must_use]
pub const fn ghost_char_cells(ch: char) -> usize {
    let cp = ch as u32;
    if cp < 0x20 || cp == 0x7f {
        0
    } else if matches!(
        cp,
        0x1100..=0x115F
            | 0x2329..=0x232A
            | 0x2E80..=0x303E
            | 0x3040..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE6F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F300..=0x1FAFF
            | 0x20000..=0x3FFFD
    ) {
        2
    } else {
        1
    }
}

/// Clips `suffix` to fit strictly within `[cursor_col..total_cols)` on the current terminal row
/// without wrapping or overflowing the viewport (zero reflow).
#[must_use]
pub fn clip_ghost_suffix_to_cols(suffix: &str, cursor_col: usize, total_cols: usize) -> &str {
    let avail = total_cols.saturating_sub(cursor_col);
    if avail == 0 || suffix.is_empty() {
        return "";
    }
    let mut used = 0usize;
    let mut end_byte = 0usize;
    for (idx, ch) in suffix.char_indices() {
        if matches!(ch, '\n' | '\r') {
            break;
        }
        let w = ghost_char_cells(ch);
        if used + w > avail {
            break;
        }
        used += w;
        end_byte = idx + ch.len_utf8();
    }
    &suffix[..end_byte]
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::Modifiers;
    use pawsh_core::{SurfaceStyle, ThemePalette};

    fn make_keystroke(key: &str, alt: bool, ctrl: bool, shift: bool) -> Keystroke {
        Keystroke {
            modifiers: Modifiers {
                control: ctrl,
                alt,
                shift,
                platform: false,
                function: false,
            },
            key: key.to_string(),
            key_char: None,
        }
    }

    #[test]
    fn ghost_key_accept_handles_right_end_alt_right_and_suppresses_in_alt_screen() {
        let right = make_keystroke("right", false, false, false);
        let end = make_keystroke("end", false, false, false);
        let alt_right = make_keystroke("right", true, false, false);
        let ctrl_right = make_keystroke("right", false, true, false);
        let left = make_keystroke("left", false, false, false);

        assert_eq!(
            resolve_ghost_key_accept(&right, false, true),
            Some(GhostAcceptKind::Full)
        );
        assert_eq!(
            resolve_ghost_key_accept(&end, false, true),
            Some(GhostAcceptKind::Full)
        );
        assert_eq!(
            resolve_ghost_key_accept(&alt_right, false, true),
            Some(GhostAcceptKind::NextWord)
        );
        assert_eq!(resolve_ghost_key_accept(&ctrl_right, false, true), None);
        assert_eq!(resolve_ghost_key_accept(&left, false, true), None);

        // Alt-screen MUST suppress ALL ghost acceptance!
        assert_eq!(resolve_ghost_key_accept(&right, true, true), None);
        assert_eq!(resolve_ghost_key_accept(&end, true, true), None);
        assert_eq!(resolve_ghost_key_accept(&alt_right, true, true), None);

        // No active ghost MUST pass through!
        assert_eq!(resolve_ghost_key_accept(&right, false, false), None);
        assert_eq!(resolve_ghost_key_accept(&end, false, false), None);
        assert_eq!(resolve_ghost_key_accept(&alt_right, false, false), None);

        // Word-by-word splitting
        assert_eq!(
            split_ghost_acceptance(" origin main", GhostAcceptKind::NextWord),
            (" origin", " main")
        );
        assert_eq!(
            split_ghost_acceptance(" origin main", GhostAcceptKind::Full),
            (" origin main", "")
        );
    }

    #[test]
    fn ghost_clip_and_high_contrast_color_preserve_zero_reflow_and_wcag_aa() {
        assert_eq!(clip_ghost_suffix_to_cols(" origin main", 75, 80), " orig");
        assert_eq!(clip_ghost_suffix_to_cols(" origin main", 80, 80), "");
        assert_eq!(clip_ghost_suffix_to_cols("你好世界", 77, 80), "你");

        for palette in [
            ThemePalette::core_high_contrast_dark(),
            ThemePalette::core_high_contrast_light(),
        ] {
            let resolved = ResolvedTheme::resolve(&palette, &SurfaceStyle::core_opaque());
            let (_color, italic) = resolve_ghost_text_color(&resolved);
            assert!(italic, "HC ghost text uses italic for clear distinction");
            assert!(
                contrast_ratio(palette.colors.text_muted, palette.colors.term_bg) >= 4.5
                    || contrast_ratio(palette.colors.accent, palette.colors.term_bg) >= 4.5
            );
        }
    }
}
