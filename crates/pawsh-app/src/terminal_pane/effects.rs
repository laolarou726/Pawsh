//! Decoupled terminal wallpaper and visual shader rendering primitives (`P2.5`).
//!
//! Core `pawsh-app` defines these pure types with zero compile-time dependency on
//! `pawsh-plugin-window-effects` so `--no-default-features` builds remain 100% plugin-free
//! and incur **0 ns** overhead when no wallpaper or visual shader preset is active.

use gpui_kit::{
    AnyElement, Bounds, Corners, Hsla, IntoElement, ObjectFit, ParentElement, Pixels, Styled,
    StyledImage, Window, div, fill, hsla, img, linear_color_stop, linear_gradient, point, px, size,
    transparent_black,
};
use pawsh_core::RgbColor;
use pawsh_ui::rgb_to_hsla;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Instant;

/// Maximum number of trailing cursor positions retained when `CursorTrail` is active.
pub const MAX_CURSOR_TRAIL_SAMPLES: usize = 8;

/// Maximum scanline quad count for `SubtleCrt` so even 8K viewports remain lightweight.
const MAX_CRT_SCANLINE_QUADS: usize = 600;

/// Scaling and alignment strategy for a custom terminal background wallpaper.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WallpaperFitMode {
    #[default]
    Cover,
    Contain,
    Fill,
    Tile,
    Center,
}

/// Active custom background wallpaper parameters pushed from `pawsh.window_effects`.
#[derive(Clone, Debug, PartialEq)]
pub struct WallpaperEffectsSpec {
    pub path: PathBuf,
    pub fit: WallpaperFitMode,
    pub opacity: f32,
    pub blur_radius: f32,
    pub tint_rgb: Option<RgbColor>,
    pub tint_opacity: f32,
}

impl WallpaperEffectsSpec {
    /// Returns `true` when the wallpaper spec represents a visible image layer.
    #[inline]
    #[must_use]
    pub fn is_visible(&self) -> bool {
        self.opacity > 0.001 && !self.path.as_os_str().is_empty()
    }
}

/// Active visual post-processing shader preset kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ShaderPresetKind {
    #[default]
    None,
    SubtleCrt,
    SoftBloom,
    CursorTrail,
}

/// Active visual shader overlay parameters pushed from `pawsh.window_effects`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShaderEffectsSpec {
    pub preset: ShaderPresetKind,
    pub intensity: f32,
    pub scanline_opacity: f32,
    pub vignette_strength: f32,
    pub bloom_radius_px: f32,
    pub bloom_strength: f32,
    pub cursor_trail_decay_ms: u32,
    pub cursor_trail_opacity: f32,
}

impl ShaderEffectsSpec {
    /// Returns `true` when this shader preset has visible output.
    #[inline]
    #[must_use]
    pub fn is_active(&self) -> bool {
        !matches!(self.preset, ShaderPresetKind::None) && self.intensity > 0.001
    }
}

/// Combined wallpaper + visual shader effects applied to a `TerminalPaneView`.
///
/// Defaults to completely empty (`None` / `None`), guaranteeing zero extra elements,
/// zero timers, and zero GPU quads on the default path.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TerminalVisualEffects {
    pub wallpaper: Option<WallpaperEffectsSpec>,
    pub shader: Option<ShaderEffectsSpec>,
}

impl TerminalVisualEffects {
    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        !self.has_wallpaper() && !self.has_shader()
    }

    #[inline]
    #[must_use]
    pub fn has_wallpaper(&self) -> bool {
        self.wallpaper
            .as_ref()
            .is_some_and(WallpaperEffectsSpec::is_visible)
    }

    #[inline]
    #[must_use]
    pub fn has_shader(&self) -> bool {
        self.shader.is_some_and(|s| s.is_active())
    }

    /// Returns `(decay_ms, base_opacity)` when the `CursorTrail` shader preset is active.
    #[inline]
    #[must_use]
    pub fn cursor_trail_params(&self) -> Option<(u32, f32)> {
        let s = self.shader?;
        if s.preset == ShaderPresetKind::CursorTrail
            && s.is_active()
            && s.cursor_trail_decay_ms > 0
            && s.cursor_trail_opacity > 0.001
        {
            Some((s.cursor_trail_decay_ms, s.cursor_trail_opacity))
        } else {
            None
        }
    }
}

/// One resolved, frame-ready fading cursor trail sample in viewport grid coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CursorTrailSample {
    pub col: usize,
    pub row: usize,
    /// Normalized remaining intensity in `(0.0, 1.0]` with quadratic ease-out.
    pub alpha_factor: f32,
}

/// Bounded ring-buffer tracking recent cursor cells for the `CursorTrail` visual preset.
///
/// Remains completely empty (0 allocations, 0 timers) unless `CursorTrail` is active.
#[derive(Clone, Debug, Default)]
pub struct CursorTrailTracker {
    last_cursor: Option<(usize, usize)>,
    samples: VecDeque<(usize, usize, Instant)>,
}

impl CursorTrailTracker {
    /// Clears all tracked cursor positions and samples.
    pub fn clear(&mut self) {
        self.last_cursor = None;
        self.samples.clear();
    }

    /// Returns `true` when there are no pending fading trail samples.
    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    /// Records the current viewport cursor cell `(col, row)` at `now`.
    ///
    /// Returns `true` if the cursor moved and a new trail sample was added.
    pub fn record_cursor(&mut self, col: usize, row: usize, now: Instant) -> bool {
        let prev = self.last_cursor.replace((col, row));
        let Some((prev_col, prev_row)) = prev else {
            return false;
        };
        if prev_col == col && prev_row == row {
            return false;
        }
        if self
            .samples
            .back()
            .is_some_and(|&(c, r, _)| c == prev_col && r == prev_row)
        {
            if let Some(last) = self.samples.back_mut() {
                last.2 = now;
            }
        } else {
            if self.samples.len() >= MAX_CURSOR_TRAIL_SAMPLES {
                self.samples.pop_front();
            }
            self.samples.push_back((prev_col, prev_row, now));
        }
        true
    }

    /// Prunes expired samples older than `decay_ms` and returns active fade samples.
    pub fn snapshot_active(&mut self, now: Instant, decay_ms: u32) -> Vec<CursorTrailSample> {
        if self.samples.is_empty() || decay_ms == 0 {
            self.samples.clear();
            return Vec::new();
        }
        let decay_secs = (decay_ms as f32 / 1000.0).max(0.01);
        let mut out = Vec::with_capacity(self.samples.len());
        self.samples.retain(|&(col, row, stamp)| {
            let elapsed = now.saturating_duration_since(stamp).as_secs_f32();
            if elapsed >= decay_secs {
                false
            } else {
                let remaining = (1.0 - elapsed / decay_secs).clamp(0.0, 1.0);
                // Smooth quadratic ease-out curve.
                let alpha_factor = remaining * remaining;
                if alpha_factor > 0.005 {
                    out.push(CursorTrailSample {
                        col,
                        row,
                        alpha_factor,
                    });
                    true
                } else {
                    false
                }
            }
        });
        out
    }
}

/// Renders the absolute background wallpaper + optional tint scrim layer mounted strictly
/// behind [`crate::terminal_pane::canvas::TerminalCanvas`].
pub fn render_wallpaper_layer(spec: &WallpaperEffectsSpec) -> AnyElement {
    let opacity = spec.opacity.clamp(0.0, 1.0);
    let image_layer: AnyElement = match spec.fit {
        WallpaperFitMode::Cover => img(spec.path.clone())
            .size_full()
            .object_fit(ObjectFit::Cover)
            .opacity(opacity)
            .with_fallback(|| div().into_any_element())
            .into_any_element(),
        WallpaperFitMode::Contain => img(spec.path.clone())
            .size_full()
            .object_fit(ObjectFit::Contain)
            .opacity(opacity)
            .with_fallback(|| div().into_any_element())
            .into_any_element(),
        WallpaperFitMode::Fill => img(spec.path.clone())
            .size_full()
            .object_fit(ObjectFit::Fill)
            .opacity(opacity)
            .with_fallback(|| div().into_any_element())
            .into_any_element(),
        WallpaperFitMode::Center => div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .child(
                img(spec.path.clone())
                    .object_fit(ObjectFit::None)
                    .opacity(opacity)
                    .with_fallback(|| div().into_any_element()),
            )
            .into_any_element(),
        WallpaperFitMode::Tile => {
            // Pure-GPUI tiled grid repeating the image seamlessly without external decoding crates.
            let mut rows_col = div().size_full().flex().flex_col().overflow_hidden();
            for _ in 0..3 {
                let mut row_div = div().flex_1().w_full().flex().flex_row().overflow_hidden();
                for _ in 0..3 {
                    row_div = row_div.child(
                        div().flex_1().h_full().overflow_hidden().child(
                            img(spec.path.clone())
                                .size_full()
                                .object_fit(ObjectFit::Cover)
                                .opacity(opacity)
                                .with_fallback(|| div().into_any_element()),
                        ),
                    );
                }
                rows_col = rows_col.child(row_div);
            }
            rows_col.into_any_element()
        }
    };

    let mut layer = div()
        .absolute()
        .inset_0()
        .overflow_hidden()
        .child(image_layer);

    if let Some(tint_rgb) = spec.tint_rgb
        && spec.tint_opacity > 0.001
    {
        layer = layer.child(
            div()
                .absolute()
                .inset_0()
                .bg(rgb_to_hsla(tint_rgb, spec.tint_opacity.clamp(0.0, 1.0))),
        );
    }

    layer.into_any_element()
}

/// Paints decaying cursor trail quads strictly behind the active cursor inside `TerminalCanvas`.
#[allow(
    clippy::too_many_arguments,
    reason = "GPUI cursor trail painter threads geometry, cell metrics, and window directly"
)]
pub fn paint_cursor_trail_overlay(
    samples: &[CursorTrailSample],
    base_opacity: f32,
    cursor_color: Hsla,
    grid_left: f32,
    effective_grid_top: f32,
    cell_width: f32,
    line_height: f32,
    rows: usize,
    cols: usize,
    window: &mut Window,
) {
    if samples.is_empty() || base_opacity <= 0.001 || cell_width <= 0.0 || line_height <= 0.0 {
        return;
    }
    let radius = Corners::all(px(2.0));
    for sample in samples {
        if sample.row >= rows || sample.col >= cols {
            continue;
        }
        let alpha = (base_opacity * sample.alpha_factor).clamp(0.0, 0.85);
        if alpha <= 0.004 {
            continue;
        }
        let x = grid_left + sample.col as f32 * cell_width;
        let y = effective_grid_top + sample.row as f32 * line_height;
        let mut quad = fill(
            Bounds::new(point(px(x), px(y)), size(px(cell_width), px(line_height))),
            cursor_color.alpha(alpha),
        );
        quad.corner_radii = radius;
        window.paint_quad(quad);
    }
}

/// Paints viewport-level visual shader overlays (`SubtleCrt`, `SoftBloom`) cleanly clipped
/// inside `TerminalCanvas::paint` with zero hit-testing interference.
pub fn paint_viewport_shader_overlay(
    shader: &ShaderEffectsSpec,
    bounds: Bounds<Pixels>,
    cursor_rect: Option<Bounds<Pixels>>,
    accent: Hsla,
    cursor_color: Hsla,
    window: &mut Window,
) {
    if !shader.is_active() {
        return;
    }
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    if width <= 1.0 || height <= 1.0 {
        return;
    }

    match shader.preset {
        ShaderPresetKind::None | ShaderPresetKind::CursorTrail => {}
        ShaderPresetKind::SubtleCrt => {
            paint_subtle_crt_overlay(
                bounds,
                width,
                height,
                shader.scanline_opacity,
                shader.vignette_strength,
                window,
            );
        }
        ShaderPresetKind::SoftBloom => {
            paint_soft_bloom_overlay(
                bounds,
                width,
                height,
                cursor_rect,
                accent,
                cursor_color,
                shader.bloom_radius_px,
                shader.bloom_strength,
                window,
            );
        }
    }
}

fn paint_subtle_crt_overlay(
    bounds: Bounds<Pixels>,
    width: f32,
    height: f32,
    scanline_opacity: f32,
    vignette_strength: f32,
    window: &mut Window,
) {
    let origin_x = f32::from(bounds.origin.x);
    let origin_y = f32::from(bounds.origin.y);

    // 1) Crisp 1px horizontal scanlines spaced every >= 3px (capped at MAX_CRT_SCANLINE_QUADS).
    let scan_alpha = scanline_opacity.clamp(0.0, 0.35);
    if scan_alpha > 0.002 {
        let step = (height / MAX_CRT_SCANLINE_QUADS as f32).max(3.0);
        let line_color = hsla(0.0, 0.0, 0.0, scan_alpha);
        for idx in 0..MAX_CRT_SCANLINE_QUADS {
            let y = 1.0 + idx as f32 * step;
            if y >= height {
                break;
            }
            window.paint_quad(fill(
                Bounds::new(
                    point(px(origin_x), px(origin_y + y)),
                    size(px(width), px(1.0)),
                ),
                line_color,
            ));
        }
    }

    // 2) Soft 4-edge CRT vignette framing via GPU linear gradients.
    let vig_alpha = vignette_strength.clamp(0.0, 0.45);
    if vig_alpha > 0.002 {
        let dark = hsla(0.0, 0.0, 0.0, vig_alpha);
        let clear = transparent_black();
        let edge_h = (height * 0.14).clamp(16.0, 96.0);
        let edge_w = (width * 0.12).clamp(16.0, 96.0);

        // Top vignette
        window.paint_quad(fill(
            Bounds::new(bounds.origin, size(px(width), px(edge_h))),
            linear_gradient(
                180.0,
                linear_color_stop(dark, 0.0),
                linear_color_stop(clear, 1.0),
            ),
        ));
        // Bottom vignette
        window.paint_quad(fill(
            Bounds::new(
                point(px(origin_x), px(origin_y + height - edge_h)),
                size(px(width), px(edge_h)),
            ),
            linear_gradient(
                0.0,
                linear_color_stop(dark, 0.0),
                linear_color_stop(clear, 1.0),
            ),
        ));
        // Left vignette
        window.paint_quad(fill(
            Bounds::new(bounds.origin, size(px(edge_w), px(height))),
            linear_gradient(
                90.0,
                linear_color_stop(dark, 0.0),
                linear_color_stop(clear, 1.0),
            ),
        ));
        // Right vignette
        window.paint_quad(fill(
            Bounds::new(
                point(px(origin_x + width - edge_w), px(origin_y)),
                size(px(edge_w), px(height)),
            ),
            linear_gradient(
                270.0,
                linear_color_stop(dark, 0.0),
                linear_color_stop(clear, 1.0),
            ),
        ));
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "GPUI bloom overlay painter threads viewport geometry, palette, and shader parameters"
)]
fn paint_soft_bloom_overlay(
    bounds: Bounds<Pixels>,
    width: f32,
    height: f32,
    cursor_rect: Option<Bounds<Pixels>>,
    accent: Hsla,
    cursor_color: Hsla,
    bloom_radius_px: f32,
    bloom_strength: f32,
    window: &mut Window,
) {
    let strength = bloom_strength.clamp(0.0, 0.6);
    if strength <= 0.002 {
        return;
    }
    let origin_x = f32::from(bounds.origin.x);
    let origin_y = f32::from(bounds.origin.y);
    let radius = bloom_radius_px.clamp(3.0, 24.0);
    let edge_span = (radius * 2.5)
        .clamp(12.0, 48.0)
        .min(width * 0.25)
        .min(height * 0.25);

    // Subtle soft ambient perimeter edge glow.
    let glow = accent.alpha((strength * 0.24).clamp(0.0, 0.22));
    let clear = accent.alpha(0.0);

    window.paint_quad(fill(
        Bounds::new(bounds.origin, size(px(width), px(edge_span))),
        linear_gradient(
            180.0,
            linear_color_stop(glow, 0.0),
            linear_color_stop(clear, 1.0),
        ),
    ));
    window.paint_quad(fill(
        Bounds::new(
            point(px(origin_x), px(origin_y + height - edge_span)),
            size(px(width), px(edge_span)),
        ),
        linear_gradient(
            0.0,
            linear_color_stop(glow, 0.0),
            linear_color_stop(clear, 1.0),
        ),
    ));
    window.paint_quad(fill(
        Bounds::new(bounds.origin, size(px(edge_span), px(height))),
        linear_gradient(
            90.0,
            linear_color_stop(glow, 0.0),
            linear_color_stop(clear, 1.0),
        ),
    ));
    window.paint_quad(fill(
        Bounds::new(
            point(px(origin_x + width - edge_span), px(origin_y)),
            size(px(edge_span), px(height)),
        ),
        linear_gradient(
            270.0,
            linear_color_stop(glow, 0.0),
            linear_color_stop(clear, 1.0),
        ),
    ));

    // Soft phosphor halo around the active cursor rect when visible.
    if let Some(cr) = cursor_rect
        && f32::from(cr.size.width) > 0.5
        && f32::from(cr.size.height) > 0.5
    {
        let pad = (radius * 0.6).clamp(2.0, 12.0);
        let halo_bounds = Bounds::new(
            point(cr.origin.x - px(pad), cr.origin.y - px(pad)),
            size(
                cr.size.width + px(pad * 2.0),
                cr.size.height + px(pad * 2.0),
            ),
        );
        let mut halo = fill(
            halo_bounds,
            cursor_color.alpha((strength * 0.20).clamp(0.0, 0.18)),
        );
        halo.corner_radii = Corners::all(px(pad.max(3.0)));
        window.paint_quad(halo);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn default_visual_effects_are_empty_zero_overhead() {
        let fx = TerminalVisualEffects::default();
        assert!(fx.is_empty());
        assert!(!fx.has_wallpaper());
        assert!(!fx.has_shader());
        assert!(fx.cursor_trail_params().is_none());
    }

    #[test]
    fn cursor_trail_tracker_records_caps_and_decays_cleanly() {
        let mut tracker = CursorTrailTracker::default();
        let t0 = Instant::now();
        // Initial cursor position records anchor without emitting a trail sample.
        assert!(!tracker.record_cursor(0, 0, t0));
        assert!(tracker.is_empty());

        // Same cell does not push duplicate sample.
        assert!(!tracker.record_cursor(0, 0, t0 + Duration::from_millis(5)));
        assert!(tracker.is_empty());

        // Moving across 12 cells caps retained samples at MAX_CURSOR_TRAIL_SAMPLES.
        for col in 1..=12 {
            assert!(tracker.record_cursor(col, 0, t0 + Duration::from_millis(col as u64 * 10)));
        }
        let live = tracker.snapshot_active(t0 + Duration::from_millis(125), 200);
        assert_eq!(live.len(), MAX_CURSOR_TRAIL_SAMPLES);
        // Newer samples have strictly stronger alpha than older samples.
        assert!(live.last().unwrap().alpha_factor > live.first().unwrap().alpha_factor);

        // After decay window elapses, all samples prune cleanly (auto-stop idle CPU).
        let expired = tracker.snapshot_active(t0 + Duration::from_millis(500), 200);
        assert_eq!(expired.len(), 0);
        assert!(tracker.is_empty());
    }

    #[test]
    fn cursor_trail_params_only_enabled_for_cursor_trail_preset() {
        let crt = TerminalVisualEffects {
            wallpaper: None,
            shader: Some(ShaderEffectsSpec {
                preset: ShaderPresetKind::SubtleCrt,
                intensity: 0.4,
                scanline_opacity: 0.1,
                vignette_strength: 0.15,
                bloom_radius_px: 0.0,
                bloom_strength: 0.0,
                cursor_trail_decay_ms: 0,
                cursor_trail_opacity: 0.0,
            }),
        };
        assert!(crt.has_shader());
        assert!(crt.cursor_trail_params().is_none());

        let trail = TerminalVisualEffects {
            wallpaper: None,
            shader: Some(ShaderEffectsSpec {
                preset: ShaderPresetKind::CursorTrail,
                intensity: 0.5,
                scanline_opacity: 0.0,
                vignette_strength: 0.0,
                bloom_radius_px: 0.0,
                bloom_strength: 0.0,
                cursor_trail_decay_ms: 165,
                cursor_trail_opacity: 0.42,
            }),
        };
        assert_eq!(trail.cursor_trail_params(), Some((165, 0.42)));
    }
}
