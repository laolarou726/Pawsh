//! Downsampled live workspace backdrop blur publisher for in-app frosted acrylic panels.
//!
//! Because GPUI 0.3 has no in-scene `backdrop-filter: blur()` shader, floating modals, popovers,
//! menus, toasts, and tooltips sample a per-window blurred snapshot registered in
//! [`pawsh_ui::WindowBackdropBlurMap`]. This module rasterizes a compact `1/6`-scale RGB
//! representation of the active terminal panes and window chrome, runs a fast 3-pass separable
//! box blur via [`pawsh_ui::build_blurred_backdrop_image`], caches it by a structural/content
//! fingerprint hash, and drops superseded GPU atlas images with `window.drop_image(...)`.

use crate::terminal_pane::TerminalPaneView;
use crate::workbench::state::{WorkspaceTab, layout_leaves};
use gpui::{App, Bounds, Entity, RenderImage, Window, point, px, size};
use pawsh_core::{BackdropMode, CellFlags, PackedColor, PaneId, RgbColor, resolve_xterm_256};
use pawsh_ui::{
    BackdropBlurLayer, ResolvedTheme, STATUSBAR_HEIGHT, TITLEBAR_HEIGHT, WindowBackdropBlurMap,
    build_blurred_backdrop_image,
};
use rustc_hash::FxHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

const DOWNSCALE_FACTOR: f32 = 6.0;
const MIN_BUF_W: u32 = 64;
const MAX_BUF_W: u32 = 320;
const MIN_BUF_H: u32 = 48;
const MAX_BUF_H: u32 = 220;

/// Per-window cache preventing redundant blur recomputation on unrelated workbench redraws.
#[derive(Default)]
pub struct BackdropBlurCache {
    last_key: Option<u64>,
    current_image: Option<Arc<RenderImage>>,
}

impl BackdropBlurCache {
    /// Clears the cached key & image and removes the window entry from [`WindowBackdropBlurMap`],
    /// freeing the superseded atlas tile if present.
    pub fn clear(&mut self, window: &mut Window, cx: &mut App) {
        self.last_key = None;
        let window_id = window.window_handle().window_id();
        if cx.has_global::<WindowBackdropBlurMap>() {
            let removed = cx
                .global_mut::<WindowBackdropBlurMap>()
                .remove_window_layer(window_id);
            if let Some(old) = removed {
                let _ = window.drop_image(old);
            }
        }
        if let Some(old) = self.current_image.take() {
            let _ = window.drop_image(old);
        }
    }
}

/// Removes a window's blurred backdrop entry when the window closes.
pub fn remove_window_backdrop_blur(window: &mut Window, cx: &mut App) {
    let window_id = window.window_handle().window_id();
    if cx.has_global::<WindowBackdropBlurMap>()
        && let Some(old) = cx
            .global_mut::<WindowBackdropBlurMap>()
            .remove_window_layer(window_id)
    {
        let _ = window.drop_image(old);
    }
}

/// Rebuilds and publishes the downsampled blurred workspace snapshot when acrylic mode is active
/// and the viewport, theme, blur radius, or visible pane content changed.
#[allow(clippy::too_many_arguments)]
pub fn sync_window_backdrop_blur<S: std::hash::BuildHasher>(
    cache: &mut BackdropBlurCache,
    theme: &ResolvedTheme,
    active_tab: Option<&WorkspaceTab>,
    pane_views: &HashMap<PaneId, Entity<TerminalPaneView>, S>,
    has_left_sidebar: bool,
    has_right_drawer: bool,
    has_bottom_bar: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let style = &theme.surface_style;
    if style.backdrop_mode != BackdropMode::Acrylic || style.blur_radius <= 0.5 {
        if cache.last_key.is_some() || cache.current_image.is_some() {
            cache.clear(window, cx);
        }
        return;
    }

    let vp = window.viewport_size();
    let vp_w: f32 = vp.width.into();
    let vp_h: f32 = vp.height.into();
    if !vp_w.is_finite() || !vp_h.is_finite() || vp_w < 8.0 || vp_h < 8.0 {
        return;
    }

    let leaves = active_tab
        .filter(|t| !t.is_plugin_view())
        .map_or_default(|t| layout_leaves(&t.layout));

    let mut hasher = FxHasher::default();
    (vp_w.round() as u32).hash(&mut hasher);
    (vp_h.round() as u32).hash(&mut hasher);
    theme.theme_gen.hash(&mut hasher);
    ((style.blur_radius * 10.0).round() as u32).hash(&mut hasher);
    active_tab.map(|t| t.id.as_u64()).hash(&mut hasher);
    active_tab
        .is_some_and(WorkspaceTab::is_plugin_view)
        .hash(&mut hasher);
    has_left_sidebar.hash(&mut hasher);
    has_right_drawer.hash(&mut hasher);
    has_bottom_bar.hash(&mut hasher);

    for &(pane_id, _) in &leaves {
        pane_id.as_u64().hash(&mut hasher);
        if let Some(pane_entity) = pane_views.get(&pane_id) {
            let pane = pane_entity.read(cx);
            let b = pane.bounds();
            let bx: f32 = b.origin.x.into();
            let by: f32 = b.origin.y.into();
            let bw: f32 = b.size.width.into();
            let bh: f32 = b.size.height.into();
            (bx.round() as i32).hash(&mut hasher);
            (by.round() as i32).hash(&mut hasher);
            (bw.round() as u32).hash(&mut hasher);
            (bh.round() as u32).hash(&mut hasher);
            let snap = pane.snapshot();
            snap.generation.hash(&mut hasher);
            snap.cursor.col.hash(&mut hasher);
            snap.cursor.row.hash(&mut hasher);
            snap.cursor.visible.hash(&mut hasher);
        }
    }

    let key = hasher.finish();
    if cache.last_key == Some(key) && cache.current_image.is_some() {
        return;
    }

    let buf_w = (vp_w / DOWNSCALE_FACTOR)
        .round()
        .clamp(MIN_BUF_W as f32, MAX_BUF_W as f32) as u32;
    let buf_h = (vp_h / DOWNSCALE_FACTOR)
        .round()
        .clamp(MIN_BUF_H as f32, MAX_BUF_H as f32) as u32;
    let sx = buf_w as f32 / vp_w;
    let sy = buf_h as f32 / vp_h;

    let bw = buf_w as usize;
    let bh = buf_h as usize;
    let c = &theme.palette.colors;
    let base_bg = c.bg;
    let chrome_rgb = c.surface.lerp(c.bg, 0.28);

    let mut rgb = vec![0u8; bw * bh * 3];
    fill_rect(&mut rgb, bw, bh, 0, 0, bw, bh, base_bg);

    // Top titlebar chrome strip.
    let tb_y1 = ((TITLEBAR_HEIGHT * sy).round() as usize).min(bh);
    fill_rect(&mut rgb, bw, bh, 0, 0, bw, tb_y1, chrome_rgb);

    // Bottom status bar chrome strip.
    let sb_y0 = if has_bottom_bar {
        bh.saturating_sub((STATUSBAR_HEIGHT * sy).round() as usize)
    } else {
        bh
    };
    if has_bottom_bar && sb_y0 < bh {
        fill_rect(&mut rgb, bw, bh, 0, sb_y0, bw, bh, chrome_rgb);
    }

    let is_plugin_tab = active_tab.is_some_and(WorkspaceTab::is_plugin_view);
    if is_plugin_tab {
        fill_rect(&mut rgb, bw, bh, 0, tb_y1, bw, sb_y0, c.surface);
        // Subtle accent band so frosted modals/popovers over plugin views pick up soft color depth.
        let band_h = ((sb_y0.saturating_sub(tb_y1)) / 4).max(1);
        let accent_wash = c.surface.lerp(c.accent, 0.14);
        fill_rect(
            &mut rgb,
            bw,
            bh,
            0,
            tb_y1,
            bw,
            (tb_y1 + band_h).min(sb_y0),
            accent_wash,
        );
    } else {
        let padding = style.terminal_padding;
        let term_bg = c.term_bg;
        let term_fg = c.term_fg;
        let ansi_rgb = &theme.ansi_rgb;

        for &(pane_id, _) in &leaves {
            let Some(pane_entity) = pane_views.get(&pane_id) else {
                continue;
            };
            let pane = pane_entity.read(cx);
            let snap = pane.snapshot();
            let metrics = pane.cell_metrics();
            let mut pb = pane.bounds();
            let pb_w: f32 = pb.size.width.into();
            let pb_h: f32 = pb.size.height.into();
            if pb_w <= 1.0 || pb_h <= 1.0 {
                // First frame before prepaint: approximate the workspace content rectangle.
                pb = Bounds::new(
                    point(px(0.0), px(TITLEBAR_HEIGHT)),
                    size(
                        px(vp_w),
                        px((vp_h
                            - TITLEBAR_HEIGHT
                            - if has_bottom_bar {
                                STATUSBAR_HEIGHT
                            } else {
                                0.0
                            })
                        .max(1.0)),
                    ),
                );
            }

            let origin_x: f32 = pb.origin.x.into();
            let origin_y: f32 = pb.origin.y.into();
            let pw: f32 = pb.size.width.into();
            let ph: f32 = pb.size.height.into();

            let px0 = ((origin_x * sx).floor() as i32).clamp(0, bw as i32) as usize;
            let py0 = ((origin_y * sy).floor() as i32).clamp(0, bh as i32) as usize;
            let px1 = (((origin_x + pw) * sx).ceil() as i32).clamp(0, bw as i32) as usize;
            let py1 = (((origin_y + ph) * sy).ceil() as i32).clamp(0, bh as i32) as usize;
            fill_rect(&mut rgb, bw, bh, px0, py0, px1, py1, term_bg);

            let cell_w = metrics.cell_width.max(1.0);
            let line_h = metrics.line_height.max(1.0);
            let grid_left = origin_x + padding;
            let grid_top = origin_y + padding;
            let max_rows = (((ph - padding).max(0.0)) / line_h).ceil() as usize;
            let visible_rows = (snap.size.rows as usize).min(snap.rows.len()).min(max_rows);

            for (row_idx, row) in snap.rows.iter().take(visible_rows).enumerate() {
                let ry0 = (((grid_top + row_idx as f32 * line_h) * sy).floor() as i32)
                    .clamp(py0 as i32, py1 as i32) as usize;
                let ry1 = (((grid_top + (row_idx + 1) as f32 * line_h) * sy).ceil() as i32)
                    .clamp(py0 as i32, py1 as i32) as usize;
                if ry1 <= ry0 {
                    continue;
                }

                for (col_idx, cell) in row.cells.iter().enumerate() {
                    let has_glyph = cell.ch != ' '
                        && cell.ch != '\0'
                        && !cell.flags.contains(CellFlags::HIDDEN);
                    let is_inverse = cell.flags.contains(CellFlags::INVERSE);
                    let has_explicit_bg = !cell.bg.is_default_bg();
                    if !has_glyph && !is_inverse && !has_explicit_bg {
                        continue;
                    }

                    let cx0 = (((grid_left + col_idx as f32 * cell_w) * sx).floor() as i32)
                        .clamp(px0 as i32, px1 as i32) as usize;
                    let cx1 = (((grid_left + (col_idx + 1) as f32 * cell_w) * sx).ceil() as i32)
                        .clamp(px0 as i32, px1 as i32) as usize;
                    if cx1 <= cx0 {
                        continue;
                    }

                    let mut fg_rgb = resolve_packed_rgb(cell.fg, true, ansi_rgb, term_fg, term_bg);
                    let mut bg_rgb = resolve_packed_rgb(cell.bg, false, ansi_rgb, term_fg, term_bg);
                    if is_inverse {
                        std::mem::swap(&mut fg_rgb, &mut bg_rgb);
                    }
                    let painted = if has_glyph {
                        let weight = if matches!(cell.ch, '\u{2500}'..='\u{259F}') {
                            0.78
                        } else if cell.flags.contains(CellFlags::BOLD) {
                            0.56
                        } else {
                            0.42
                        };
                        let eff_weight = if cell.flags.contains(CellFlags::DIM) {
                            weight * 0.62
                        } else {
                            weight
                        };
                        bg_rgb.lerp(fg_rgb, eff_weight)
                    } else {
                        bg_rgb
                    };
                    fill_rect(&mut rgb, bw, bh, cx0, ry0, cx1, ry1, painted);
                }
            }

            // Soft cursor glow spot.
            if snap.cursor.visible {
                let cx0 = (((grid_left + snap.cursor.col as f32 * cell_w) * sx).floor() as i32)
                    .clamp(px0 as i32, px1 as i32) as usize;
                let cx1 = (((grid_left + (snap.cursor.col + 1) as f32 * cell_w) * sx).ceil() as i32)
                    .clamp(px0 as i32, px1 as i32) as usize;
                let cy0 = (((grid_top + snap.cursor.row as f32 * line_h) * sy).floor() as i32)
                    .clamp(py0 as i32, py1 as i32) as usize;
                let cy1 = (((grid_top + (snap.cursor.row + 1) as f32 * line_h) * sy).ceil() as i32)
                    .clamp(py0 as i32, py1 as i32) as usize;
                if cx1 > cx0 && cy1 > cy0 {
                    fill_rect(&mut rgb, bw, bh, cx0, cy0, cx1, cy1, c.cursor);
                }
            }
        }
    }

    let Some(img) =
        build_blurred_backdrop_image(buf_w, buf_h, &rgb, style.blur_radius, DOWNSCALE_FACTOR)
    else {
        return;
    };

    if !cx.has_global::<WindowBackdropBlurMap>() {
        cx.set_global(WindowBackdropBlurMap::default());
    }
    let window_id = window.window_handle().window_id();
    let layer = BackdropBlurLayer {
        image: Some(Arc::clone(&img)),
        viewport_bounds: Bounds::new(point(px(0.0), px(0.0)), size(px(vp_w), px(vp_h))),
        blur_radius: style.blur_radius,
    };
    let replaced = cx
        .global_mut::<WindowBackdropBlurMap>()
        .set_window_layer(window_id, layer);
    if let Some(old) = replaced {
        let _ = window.drop_image(old);
    }

    cache.last_key = Some(key);
    cache.current_image = Some(img);
}

#[inline]
fn resolve_packed_rgb(
    packed: PackedColor,
    is_fg: bool,
    ansi_rgb: &[RgbColor; 16],
    term_fg: RgbColor,
    term_bg: RgbColor,
) -> RgbColor {
    match packed.tag() {
        PackedColor::TAG_DEFAULT_BG => term_bg,
        PackedColor::TAG_INDEXED => {
            let idx = (packed.raw_bits() & 0xFF) as u8;
            resolve_xterm_256(idx, ansi_rgb)
        }
        PackedColor::TAG_RGB => RgbColor::from_u32(packed.raw_bits() & 0x00FF_FFFF),
        // Includes PackedColor::TAG_DEFAULT_FG
        _ => {
            if is_fg {
                term_fg
            } else {
                term_bg
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn fill_rect(
    rgb: &mut [u8],
    bw: usize,
    bh: usize,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    color: RgbColor,
) {
    let x1 = x1.min(bw);
    let y1 = y1.min(bh);
    for y in y0..y1 {
        let row_start = y * bw * 3;
        for x in x0..x1 {
            let idx = row_start + x * 3;
            rgb[idx] = color.r;
            rgb[idx + 1] = color.g;
            rgb[idx + 2] = color.b;
        }
    }
}
