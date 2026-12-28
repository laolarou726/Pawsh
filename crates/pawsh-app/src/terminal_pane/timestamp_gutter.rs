//! Per-line left-gutter output timestamp (`[HH:MM:SS]`) layout, formatting, and GPU painting.
//!
//! Renders crisp, theme-aware local timestamps to the left of primary-screen terminal output
//! for both local PTY and remote SSH sessions, automatically suppressing itself inside
//! alternate-screen TUIs (`vim`, `htop`, `less`) so full-screen apps keep full terminal width.

use std::sync::OnceLock;

use gpui_kit::{
    App, Bounds, FontWeight, Hsla, Pixels, SharedString, TextAlign, TextRun, Window, fill, point,
    px, size,
};
use pawsh_core::{TerminalModeFlags, TerminalRow, TerminalSnapshot};
use pawsh_ui::{ResolvedTheme, rgb_to_hsla};

use super::font_plan::ResolvedFontBundle;

/// Fixed ASCII character width of `[HH:MM:SS]`.
pub const TIMESTAMP_CHARS: usize = 10;

/// Returns `true` when the left per-line timestamp gutter should be rendered and reserved
/// in viewport column/mouse geometry (disabled automatically in `ALT_SCREEN`).
#[inline]
#[must_use]
pub const fn is_timestamp_gutter_active(
    show_line_timestamps: bool,
    mode: TerminalModeFlags,
) -> bool {
    show_line_timestamps && !mode.contains(TerminalModeFlags::ALT_SCREEN)
}

/// Precomputed horizontal geometry (in canvas-local logical pixels) for the left timestamp gutter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimestampGutterLayout {
    /// Canvas-local X where the active-row gutter highlight rectangle starts.
    pub bg_left: f32,
    /// Canvas-local X where the active-row gutter highlight rectangle ends (at the divider).
    pub bg_right: f32,
    /// Canvas-local X where the `[HH:MM:SS]` text starts (clears Command Blocks' 3px left stripe).
    pub text_x: f32,
    /// Canvas-local X of the subtle 1px vertical separator between timestamps and terminal text.
    pub divider_x: f32,
    /// Canvas-local X where terminal column 0 begins (`padding + content_left_inset`).
    pub grid_start_x: f32,
    /// Additional left inset beyond `padding` subtracted from terminal grid width and pointer X.
    pub content_left_inset: f32,
}

/// Computes exact horizontal geometry for the `[HH:MM:SS]` left gutter from font cell width
/// and theme terminal padding.
///
/// Leaves clearance on the far left for `pawsh.command_blocks`'s 3px accent stripe (`4..7px`)
/// so both features compose cleanly without overlap.
#[inline]
#[must_use]
pub fn compute_timestamp_gutter_layout(cell_width: f32, padding: f32) -> TimestampGutterLayout {
    let cw = if cell_width.is_finite() {
        cell_width.max(1.0)
    } else {
        8.0
    };
    let pad = if padding.is_finite() {
        padding.max(0.0)
    } else {
        0.0
    };

    // Clear Command Blocks' 3px gutter stripe (`left = 4px`, `w = 3px` -> `7px`) with 4px breathing room.
    let text_x = pad.max(11.0);
    let text_width = TIMESTAMP_CHARS as f32 * cw;
    let pad_after_text = (cw * 0.75).clamp(5.0, 10.0);
    let divider_x = (text_x + text_width + pad_after_text).round();
    let pad_after_divider = (cw * 0.90).clamp(6.0, 12.0);
    let grid_start_x = divider_x + 1.0 + pad_after_divider;
    let content_left_inset = (grid_start_x - pad).max(0.0);

    TimestampGutterLayout {
        bg_left: (text_x - 3.0).max(0.0),
        bg_right: (divider_x - 1.0).max(text_x + text_width),
        text_x,
        divider_x,
        grid_start_x,
        content_left_inset,
    }
}

/// Cached host local timezone so gutter painting never queries `TimeZone::system()` per frame.
#[inline]
fn cached_system_tz() -> &'static jiff::tz::TimeZone {
    static SYSTEM_TZ: OnceLock<jiff::tz::TimeZone> = OnceLock::new();
    SYSTEM_TZ.get_or_init(jiff::tz::TimeZone::system)
}

/// Formats a Unix millisecond timestamp as `[HH:MM:SS]` in `tz` with zero heap allocations.
#[inline]
#[must_use]
pub fn format_gutter_timestamp_bytes(
    unix_ms: u64,
    tz: &jiff::tz::TimeZone,
) -> [u8; TIMESTAMP_CHARS] {
    let (h, m, s) = if let Some(dt) = i64::try_from(unix_ms)
        .ok()
        .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
        .map(|ts| tz.to_datetime(ts))
    {
        (
            u8::try_from(dt.hour()).unwrap_or(0),
            u8::try_from(dt.minute()).unwrap_or(0),
            u8::try_from(dt.second()).unwrap_or(0),
        )
    } else {
        let day_secs = (unix_ms / 1_000) % 86_400;
        (
            u8::try_from(day_secs / 3_600).unwrap_or(0),
            u8::try_from((day_secs % 3_600) / 60).unwrap_or(0),
            u8::try_from(day_secs % 60).unwrap_or(0),
        )
    };
    [
        b'[',
        b'0' + (h / 10),
        b'0' + (h % 10),
        b':',
        b'0' + (m / 10),
        b'0' + (m % 10),
        b':',
        b'0' + (s / 10),
        b'0' + (s % 10),
        b']',
    ]
}

/// Paints the subtle vertical separator line separating the timestamp gutter from terminal text.
///
/// Drawn outside `scroll_mask` so the divider remains rock-steady during sub-pixel smooth scroll.
#[inline]
pub(super) fn paint_timestamp_gutter_divider(
    layout: TimestampGutterLayout,
    bounds: Bounds<Pixels>,
    padding: f32,
    theme: &ResolvedTheme,
    window: &mut Window,
) {
    let origin_x: f32 = bounds.origin.x.into();
    let origin_y: f32 = bounds.origin.y.into();
    let bounds_h: f32 = bounds.size.height.into();
    let divider_h = (bounds_h - padding * 2.0).max(0.0);
    if divider_h <= 0.5 {
        return;
    }
    let divider_alpha = if theme.palette.is_light { 0.55 } else { 0.42 };
    let divider_color = rgb_to_hsla(theme.palette.colors.border, divider_alpha);
    window.paint_quad(fill(
        Bounds::new(
            point(px(origin_x + layout.divider_x), px(origin_y + padding)),
            size(px(1.0), px(divider_h)),
        ),
        divider_color,
    ));
}

/// Paints per-line `[HH:MM:SS]` timestamps inside the viewport's `scroll_mask`, highlighting
/// the active cursor row (or Vi cursor row) distinctly to match the user's reference style.
#[allow(
    clippy::too_many_arguments,
    reason = "gutter painter receives precomputed layout, snapshot, overscan row, cursor state, theme, font bundle, and GPUI paint context"
)]
pub(super) fn paint_timestamp_gutter_rows(
    layout: TimestampGutterLayout,
    bounds: Bounds<Pixels>,
    effective_grid_top: f32,
    visible_rows: usize,
    snapshot: &TerminalSnapshot,
    overscan_top_row: Option<&TerminalRow>,
    vi_cursor: Option<(usize, usize)>,
    scroll_offset_y: f32,
    theme: &ResolvedTheme,
    font_bundle: &ResolvedFontBundle,
    window: &mut Window,
    cx: &mut App,
) {
    let tz = cached_system_tz();
    let metrics = font_bundle.metrics;
    let origin_x: f32 = bounds.origin.x.into();
    let text_origin_x = origin_x + layout.text_x;
    let line_height_px = px(metrics.line_height);
    let font_size_px = px(metrics.font_size);
    let baseline_offset_y = font_bundle.baseline_offset_y;

    let muted_alpha = if theme.palette.is_light { 0.78 } else { 0.64 };
    let normal_fg = rgb_to_hsla(theme.palette.colors.text_muted, muted_alpha);
    let active_fg = theme.accent;
    let active_bg = rgb_to_hsla(
        theme.palette.colors.accent,
        if theme.palette.is_light { 0.14 } else { 0.18 },
    );

    let active_row: Option<usize> = if let Some((_, vi_row)) = vi_cursor {
        Some(vi_row)
    } else if snapshot.display_offset == 0 && snapshot.cursor.visible {
        Some(snapshot.cursor.row)
    } else {
        None
    };

    // Overscan top row during smooth sub-pixel scroll.
    if scroll_offset_y > 0.001
        && let Some(over) = overscan_top_row
        && over.timestamp_unix_ms > 0
    {
        let bytes = format_gutter_timestamp_bytes(over.timestamp_unix_ms, tz);
        paint_timestamp_chars(
            &bytes,
            text_origin_x,
            effective_grid_top - metrics.line_height,
            metrics.cell_width,
            line_height_px,
            font_size_px,
            baseline_offset_y,
            normal_fg,
            false,
            font_bundle,
            window,
            cx,
        );
    }

    let row_count = visible_rows.min(snapshot.rows.len());
    for row_idx in 0..row_count {
        let ts = snapshot.rows[row_idx].timestamp_unix_ms;
        if ts == 0 {
            continue;
        }
        let row_y = effective_grid_top + row_idx as f32 * metrics.line_height;
        let is_active = active_row == Some(row_idx);

        if is_active {
            let hl_w = (layout.bg_right - layout.bg_left).max(0.0);
            if hl_w > 0.5 {
                let mut quad = fill(
                    Bounds::new(
                        point(px(origin_x + layout.bg_left), px(row_y)),
                        size(px(hl_w), line_height_px),
                    ),
                    active_bg,
                );
                quad.corner_radii = gpui_kit::Corners::all(px(3.0));
                window.paint_quad(quad);
            }
        }

        let bytes = format_gutter_timestamp_bytes(ts, tz);
        paint_timestamp_chars(
            &bytes,
            text_origin_x,
            row_y,
            metrics.cell_width,
            line_height_px,
            font_size_px,
            baseline_offset_y,
            if is_active { active_fg } else { normal_fg },
            is_active,
            font_bundle,
            window,
            cx,
        );
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "low-level glyph painter forwards font metrics, color, style flag, and GPUI paint handles"
)]
#[inline]
fn paint_timestamp_chars(
    bytes: &[u8; TIMESTAMP_CHARS],
    origin_x: f32,
    row_y: f32,
    cell_width: f32,
    line_height_px: Pixels,
    font_size_px: Pixels,
    baseline_offset_y: Pixels,
    color: Hsla,
    bold: bool,
    font_bundle: &ResolvedFontBundle,
    window: &mut Window,
    cx: &mut App,
) {
    // Tier-1 zero-allocation direct glyph path when ASCII atlas is ready.
    let style_idx = u8::from(bold);
    if font_bundle.ascii_atlas_ready {
        let row_y_px = px(row_y);
        for (i, &b) in bytes.iter().enumerate() {
            if let Some(entry) = font_bundle.ascii_glyph(style_idx, b) {
                let gx = origin_x + i as f32 * cell_width;
                let _ = window.paint_glyph(
                    point(px(gx), row_y_px + baseline_offset_y + entry.y_offset),
                    entry.font_id,
                    entry.glyph_id,
                    font_size_px,
                    color,
                );
            }
        }
        return;
    }

    // Fallback when direct ASCII glyph atlas is unavailable (e.g. headless test font system).
    if let Ok(text) = std::str::from_utf8(bytes) {
        let mut font = font_bundle.font_for(bold, false).clone();
        if bold {
            font.weight = FontWeight::SEMIBOLD;
        }
        let run = TextRun {
            len: text.len(),
            font,
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = window.text_system().shape_line(
            SharedString::from(text.to_owned()),
            font_size_px,
            &[run],
            Some(px(cell_width)),
        );
        let _ = shaped.paint(
            point(px(origin_x), px(row_y)),
            line_height_px,
            TextAlign::Left,
            None,
            window,
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal_pane::font_plan::{CellMetrics, pixel_to_cell};

    #[test]
    fn alt_screen_suppresses_timestamp_gutter_even_when_enabled() {
        assert!(!is_timestamp_gutter_active(
            false,
            TerminalModeFlags::empty()
        ));
        assert!(is_timestamp_gutter_active(
            true,
            TerminalModeFlags::SHOW_CURSOR
        ));
        assert!(!is_timestamp_gutter_active(
            true,
            TerminalModeFlags::SHOW_CURSOR | TerminalModeFlags::ALT_SCREEN
        ));
    }

    #[test]
    fn format_gutter_timestamp_bytes_formats_exact_hh_mm_ss_in_tz() {
        let utc = jiff::tz::TimeZone::UTC;
        // 2026-01-01T21:02:55Z
        let ts_ms = 1_767_301_375_000u64;
        let bytes = format_gutter_timestamp_bytes(ts_ms, &utc);
        assert_eq!(&bytes, b"[21:02:55]");

        let plus8 = jiff::tz::TimeZone::fixed(jiff::tz::offset(8));
        let bytes_p8 = format_gutter_timestamp_bytes(ts_ms, &plus8);
        assert_eq!(&bytes_p8, b"[05:02:55]");

        // Midnight edge case
        let midnight = format_gutter_timestamp_bytes(0, &utc);
        assert_eq!(&midnight, b"[00:00:00]");
    }

    #[test]
    fn gutter_layout_clears_command_block_stripe_and_aligns_columns_and_hit_testing() {
        let metrics = CellMetrics {
            cell_width: 8.0,
            line_height: 18.0,
            font_size: 13.5,
        };
        let padding = 8.0;
        let layout = compute_timestamp_gutter_layout(metrics.cell_width, padding);

        // Clears Command Blocks' 3px left accent stripe (`left = 4px`, `w = 3px` -> right edge 7px).
        assert!(layout.text_x >= 11.0);
        assert!(layout.divider_x > layout.text_x + 10.0 * metrics.cell_width);
        assert!(layout.grid_start_x > layout.divider_x + 1.0);
        assert!((padding + layout.content_left_inset - layout.grid_start_x).abs() < 1e-4);

        // Grid columns fit strictly inside viewport width without right-edge overflow!
        let bounds_w = 800.0;
        let bounds_h = 400.0;
        let without_gutter = metrics.grid_size_for_bounds(bounds_w, bounds_h, padding);
        let with_gutter = metrics.grid_size_for_bounds(
            (bounds_w - layout.content_left_inset).max(0.0),
            bounds_h,
            padding,
        );
        assert!(with_gutter.cols < without_gutter.cols);
        assert_eq!(with_gutter.rows, without_gutter.rows);
        let right_edge_px = layout.grid_start_x + f32::from(with_gutter.cols) * metrics.cell_width;
        assert!(
            right_edge_px <= bounds_w - padding + 1e-3,
            "terminal columns overflowed right edge: right_edge={right_edge_px}, max={}",
            bounds_w - padding
        );

        // Mouse hit-testing with subtracted content_left_inset maps column centers identically!
        for target_col in [0u16, 1, 5, with_gutter.cols - 1] {
            let cell_center_x =
                layout.grid_start_x + (f32::from(target_col) + 0.5) * metrics.cell_width;
            let cell_center_y = padding + 2.5 * metrics.line_height;
            let (col, row) = pixel_to_cell(
                point(
                    px(cell_center_x - layout.content_left_inset),
                    px(cell_center_y),
                ),
                metrics,
                padding,
                with_gutter.cols,
                with_gutter.rows,
            );
            assert_eq!(col, target_col);
            assert_eq!(row, 2);
        }

        // Clicking inside the left gutter safely clamps to col 0 (no underflow/panic).
        let (gutter_col, gutter_row) = pixel_to_cell(
            point(
                px(layout.text_x - layout.content_left_inset),
                px(padding + 1.0),
            ),
            metrics,
            padding,
            with_gutter.cols,
            with_gutter.rows,
        );
        assert_eq!((gutter_col, gutter_row), (0, 0));

        // Non-finite inputs degrade cleanly without NaN.
        let safe = compute_timestamp_gutter_layout(f32::NAN, f32::NEG_INFINITY);
        assert!(safe.grid_start_x.is_finite() && safe.content_left_inset.is_finite());
    }
}
