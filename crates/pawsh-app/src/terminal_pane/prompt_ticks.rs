//! Scrollbar OSC 133 prompt mark tick coordinate mapping, 2 px vertical deduplication cache,
//! High-Contrast & `ui_rem`-scaled color/geometry resolution, and GPU quad painter.

use gpui_kit::{Bounds, Corners, Hsla, Pixels, Window, fill, point, px, size};
use pawsh_core::{PromptMark, PromptMarkStatus};
use pawsh_ui::ResolvedTheme;
use std::sync::Arc;

/// Deduplicated scrollbar prompt tick positioned relative to the scrollbar track top.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollbarPromptTick {
    pub rel_y: f32,
    pub status: PromptMarkStatus,
}

/// Per-pane cache of 2 px Y-bucketed OSC 133 prompt ticks keyed by
/// `(marks_ptr, total_lines, oldest_abs, track_h_bits, tick_h_bits)`.
///
/// Eliminates per-frame scanning over up to `MAX_COMMAND_BLOCKS` (`2_000`) prompt marks while
/// preserving highest visual severity (`Failed > Running > Success > Neutral`) when multiple
/// marks share the same 2 px vertical pixel bucket.
#[derive(Debug, Default)]
pub struct CachedPromptTicks {
    marks: Option<Arc<[PromptMark]>>,
    total_lines: usize,
    oldest_abs: u64,
    track_h_bits: u32,
    tick_h_bits: u32,
    ticks: Vec<ScrollbarPromptTick>,
    rebuilds: u64,
}

impl CachedPromptTicks {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Ensures deduplicated 2 px Y-bucketed ticks are up-to-date for
    /// `(marks, total_lines, oldest_abs, track_h, tick_h)` and returns them.
    pub fn ensure_ticks(
        &mut self,
        marks: &Arc<[PromptMark]>,
        total_lines: usize,
        oldest_abs: u64,
        track_h: f32,
        tick_h: f32,
    ) -> &[ScrollbarPromptTick] {
        let track_h_bits = track_h.to_bits();
        let tick_h_bits = tick_h.to_bits();
        let hit = self.marks.as_ref().is_some_and(|cached| {
            Arc::ptr_eq(cached, marks)
                && self.total_lines == total_lines
                && self.oldest_abs == oldest_abs
                && self.track_h_bits == track_h_bits
                && self.tick_h_bits == tick_h_bits
        });
        if !hit {
            compute_prompt_tick_layout(
                marks,
                total_lines,
                oldest_abs,
                track_h,
                tick_h,
                &mut self.ticks,
            );
            self.marks = Some(Arc::clone(marks));
            self.total_lines = total_lines;
            self.oldest_abs = oldest_abs;
            self.track_h_bits = track_h_bits;
            self.tick_h_bits = tick_h_bits;
            self.rebuilds = self.rebuilds.saturating_add(1);
        }
        &self.ticks
    }

    #[inline]
    pub fn clear(&mut self) {
        if self.marks.is_some() {
            self.marks = None;
            self.ticks.clear();
        }
    }

    #[inline]
    #[must_use]
    pub fn ticks(&self) -> &[ScrollbarPromptTick] {
        &self.ticks
    }

    #[inline]
    #[must_use]
    pub const fn rebuilds(&self) -> u64 {
        self.rebuilds
    }
}

/// Computes deduplicated 2 px Y-bucketed [`ScrollbarPromptTick`] offsets (relative to `track_top`)
/// for retained OSC 133 `marks` across `[oldest_abs .. oldest_abs + total_lines)`.
pub fn compute_prompt_tick_layout(
    marks: &[PromptMark],
    total_lines: usize,
    oldest_abs: u64,
    track_h: f32,
    tick_h: f32,
    out: &mut Vec<ScrollbarPromptTick>,
) {
    out.clear();
    if total_lines == 0 || marks.is_empty() || track_h <= 0.0 {
        return;
    }

    let denom = total_lines as f32;
    let span_h = (track_h - tick_h).max(0.0);
    let mut last_bucket: i32 = i32::MIN;

    for mark in marks {
        if mark.abs_line < oldest_abs {
            continue;
        }
        let rel_u64 = mark.abs_line.saturating_sub(oldest_abs);
        if rel_u64 >= total_lines as u64 {
            continue;
        }
        let rel = rel_u64 as f32;
        let frac = (rel / denom).clamp(0.0, 1.0);
        let rel_y = frac * span_h;
        let bucket_f = (rel_y * 0.5).floor();
        let bucket = if bucket_f.is_finite() {
            let clamped = f64::from(bucket_f).clamp(0.0, f64::from(i32::MAX));
            #[expect(
                clippy::cast_possible_truncation,
                reason = "scrollbar prompt-tick vertical bucket index is finite and clamped into i32 bounds via exact f64 bounds"
            )]
            {
                clamped as i32
            }
        } else {
            i32::MAX
        };
        if bucket == last_bucket {
            if let Some(prev) = out.last_mut()
                && mark.status.priority() > prev.status.priority()
            {
                prev.status = mark.status;
            }
            continue;
        }
        last_bucket = bucket;
        out.push(ScrollbarPromptTick {
            rel_y,
            status: mark.status,
        });
    }
}

/// Resolves scaled `(tick_w, tick_h)` in logical pixels from the window's `rem_size` (`ui_rem` scale).
#[inline]
#[must_use]
pub fn prompt_tick_dimensions(rem_size_px: f32) -> (f32, f32) {
    let rem_scale = if rem_size_px.is_finite() && rem_size_px > 0.0 {
        (rem_size_px / 16.0).clamp(0.75, 2.0)
    } else {
        1.0
    };
    let tick_w = (6.0 * rem_scale).round().clamp(5.0, 10.0);
    let tick_h = (2.0 * rem_scale).round().clamp(2.0, 4.0);
    (tick_w, tick_h)
}

/// Resolves the prompt mark tick color for `status` respecting High-Contrast themes and visibility.
#[inline]
#[must_use]
pub fn resolve_scrollbar_prompt_tick_color(
    status: PromptMarkStatus,
    theme: &ResolvedTheme,
    scrollbar_visible: bool,
) -> Hsla {
    if theme.palette.high_contrast {
        return match status {
            PromptMarkStatus::Failed => theme.danger,
            PromptMarkStatus::Running => theme.accent,
            PromptMarkStatus::Success => theme.success,
            PromptMarkStatus::Neutral => theme.text,
        };
    }

    let (mut color, active_alpha, idle_alpha) = match status {
        PromptMarkStatus::Failed => (theme.danger, 0.92, 0.72),
        PromptMarkStatus::Running => (theme.accent, 0.88, 0.65),
        PromptMarkStatus::Success => (theme.success, 0.78, 0.50),
        PromptMarkStatus::Neutral => (theme.accent, 0.55, 0.35),
    };
    color.a = if scrollbar_visible {
        active_alpha
    } else {
        idle_alpha
    };
    color
}

/// Paints deduplicated OSC 133 prompt mark ticks along Core's standard overlay scrollbar track.
pub(crate) fn paint_scrollbar_prompt_ticks(
    ticks: &[ScrollbarPromptTick],
    theme: &ResolvedTheme,
    bounds: Bounds<Pixels>,
    right_inset_px: f32,
    scrollbar_visible: bool,
    window: &mut Window,
) {
    if ticks.is_empty() {
        return;
    }

    let track_pad = 6.0;
    let track_top = f32::from(bounds.origin.y) + track_pad;
    let (tick_w, tick_h) = prompt_tick_dimensions(f32::from(window.rem_size()));
    let tick_x =
        f32::from(bounds.origin.x) + f32::from(bounds.size.width) - tick_w - 2.5 - right_inset_px;
    let radius = px((tick_h * 0.5).min(1.5));

    for tick in ticks {
        let y = track_top + tick.rel_y;
        let color = resolve_scrollbar_prompt_tick_color(tick.status, theme, scrollbar_visible);
        let mut quad = fill(
            Bounds::new(point(px(tick_x), px(y)), size(px(tick_w), px(tick_h))),
            color,
        );
        quad.corner_radii = Corners::all(radius);
        window.paint_quad(quad);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{SurfaceStyle, ThemePalette};

    #[test]
    fn prompt_tick_layout_maps_coordinates_deduplicates_and_keeps_highest_severity() {
        let marks: Arc<[PromptMark]> = Arc::from(vec![
            // Evicted prompt (< oldest_abs = 20) is ignored.
            PromptMark {
                abs_line: 5,
                status: PromptMarkStatus::Failed,
            },
            // Top of retained scrollback -> rel_y = 0.0
            PromptMark {
                abs_line: 20,
                status: PromptMarkStatus::Neutral,
            },
            // Midpoint collision in same 2px bucket: Success followed by Failed -> Failed wins!
            PromptMark {
                abs_line: 520,
                status: PromptMarkStatus::Success,
            },
            PromptMark {
                abs_line: 521,
                status: PromptMarkStatus::Failed,
            },
            // Midpoint collision in reverse order: Running followed by Neutral -> Running stays!
            PromptMark {
                abs_line: 770,
                status: PromptMarkStatus::Running,
            },
            PromptMark {
                abs_line: 771,
                status: PromptMarkStatus::Neutral,
            },
            // Out-of-range mark (>= oldest_abs + total_lines = 1020) is ignored cleanly.
            PromptMark {
                abs_line: 1020,
                status: PromptMarkStatus::Failed,
            },
            PromptMark {
                abs_line: 1500,
                status: PromptMarkStatus::Success,
            },
        ]);

        let mut cache = CachedPromptTicks::new();
        {
            let ticks = cache.ensure_ticks(&marks, 1000, 20, 400.0, 2.0);
            assert_eq!(ticks.len(), 3);
            assert!((ticks[0].rel_y - 0.0).abs() < 0.01);
            assert_eq!(ticks[0].status, PromptMarkStatus::Neutral);
            assert!((ticks[1].rel_y - 199.0).abs() < 2.0);
            assert_eq!(ticks[1].status, PromptMarkStatus::Failed);
            assert!((ticks[2].rel_y - 298.5).abs() < 2.0);
            assert_eq!(ticks[2].status, PromptMarkStatus::Running);
        }
        assert_eq!(cache.rebuilds(), 1);

        // Identical key hits cache with 0 rebuilds.
        let _ = cache.ensure_ticks(&marks, 1000, 20, 400.0, 2.0);
        assert_eq!(cache.rebuilds(), 1);

        // Track height or UI-scale tick_h change rebuilds cleanly.
        let _ = cache.ensure_ticks(&marks, 1000, 20, 400.0, 3.0);
        assert_eq!(cache.rebuilds(), 2);

        cache.clear();
        assert_eq!(cache.ticks(), []);
    }

    #[test]
    fn prompt_tick_dimensions_scale_with_rem_size_and_respect_high_contrast() {
        assert_eq!(prompt_tick_dimensions(16.0), (6.0, 2.0));
        assert_eq!(prompt_tick_dimensions(24.0), (9.0, 3.0));
        assert_eq!(prompt_tick_dimensions(32.0), (10.0, 4.0));
        assert_eq!(prompt_tick_dimensions(0.0), (6.0, 2.0));

        for palette in [
            ThemePalette::core_high_contrast_dark(),
            ThemePalette::core_high_contrast_light(),
        ] {
            let hc = ResolvedTheme::resolve(&palette, &SurfaceStyle::core_opaque());
            assert_eq!(
                resolve_scrollbar_prompt_tick_color(PromptMarkStatus::Failed, &hc, false),
                hc.danger
            );
            assert_eq!(
                resolve_scrollbar_prompt_tick_color(PromptMarkStatus::Success, &hc, false),
                hc.success
            );
            assert_eq!(
                resolve_scrollbar_prompt_tick_color(PromptMarkStatus::Running, &hc, false),
                hc.accent
            );
            assert_eq!(
                resolve_scrollbar_prompt_tick_color(PromptMarkStatus::Neutral, &hc, false),
                hc.text
            );
        }
    }
}
