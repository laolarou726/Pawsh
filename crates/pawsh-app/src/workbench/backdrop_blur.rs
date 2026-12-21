//! Downsampled live workspace backdrop blur publisher for in-app frosted acrylic panels.
//!
//! Because GPUI 0.3 has no in-scene `backdrop-filter: blur()` shader, floating modals, popovers,
//! menus, toasts, and tooltips sample a per-window blurred snapshot registered in
//! [`pawsh_ui::WindowBackdropBlurMap`]. This module rasterizes a compact `1/2`-scale RGB
//! representation of the active terminal panes and window chrome, runs a linear-light dual-scale
//! Gaussian box blur with vibrancy/luminosity equalization and a 1-texel clamped border via
//! [`pawsh_ui::build_vibrant_backdrop_image_padded`], caches it with split structural/content
//! fingerprint hashes and adaptive throttling, and drops superseded GPU atlas images with
//! `window.drop_image(...)`.

use crate::terminal_pane::TerminalPaneView;
use crate::workbench::state::{WorkspaceTab, layout_leaves};
use gpui::{App, Bounds, Entity, Pixels, RenderImage, Window, point, px, size};
use pawsh_core::{BackdropMode, CellFlags, PackedColor, PaneId, RgbColor, resolve_xterm_256};
use pawsh_ui::{
    BackdropBlurLayer, ResolvedTheme, STATUSBAR_HEIGHT, TITLEBAR_HEIGHT, WindowBackdropBlurMap,
    build_vibrant_backdrop_image_padded,
};
use rustc_hash::FxHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::{Duration, Instant};

const DOWNSCALE_FACTOR: f32 = 2.0;
const MIN_BUF_W: u32 = 96;
const MAX_BUF_W: u32 = 640;
const MIN_BUF_H: u32 = 64;
const MAX_BUF_H: u32 = 400;
const ACTIVE_OVERLAY_MIN_INTERVAL: Duration = Duration::from_millis(32);
const IDLE_MIN_INTERVAL: Duration = Duration::from_millis(180);

/// Computes the viewport-space bounds corresponding to a `(buf_w + 2) × (buf_h + 2)` edge-padded
/// backdrop texture so the logical viewport `(0, 0, vp_w, vp_h)` aligns exactly with interior
/// texels `[1..=buf_w, 1..=buf_h]`.
#[inline]
fn padded_viewport_bounds(vp_w: f32, vp_h: f32, buf_w: u32, buf_h: u32) -> Bounds<Pixels> {
    let tex_w = vp_w / buf_w as f32;
    let tex_h = vp_h / buf_h as f32;
    Bounds::new(
        point(px(-tex_w), px(-tex_h)),
        size(px(vp_w + 2.0 * tex_w), px(vp_h + 2.0 * tex_h)),
    )
}

/// Computes optical ink weight for a terminal glyph cell so blurred text produces organic
/// typographic density instead of flat rectangular bars.
#[inline]
fn glyph_density_weight(ch: char, flags: CellFlags) -> f32 {
    let base = if matches!(ch, '\u{2500}'..='\u{259F}') {
        0.88
    } else if flags.contains(CellFlags::BOLD) {
        0.68
    } else if ch > '\u{007F}' {
        0.56
    } else if matches!(
        ch,
        '.' | ',' | '\'' | '`' | ':' | '-' | ';' | '_' | '~' | '|' | '\\' | '/' | '!' | '(' | ')'
    ) {
        0.26
    } else {
        0.48
    };
    if flags.contains(CellFlags::DIM) {
        base * 0.58
    } else {
        base
    }
}

/// Per-window cache preventing redundant blur recomputation on unrelated workbench redraws.
#[derive(Default)]
pub struct BackdropBlurCache {
    last_structural_key: Option<u64>,
    last_content_key: Option<u64>,
    last_overlay_active: bool,
    last_rebuild_at: Option<Instant>,
    current_image: Option<Arc<RenderImage>>,
}

impl BackdropBlurCache {
    /// Clears the cached keys & image and removes the window entry from [`WindowBackdropBlurMap`],
    /// freeing the superseded atlas tile if present.
    pub fn clear(&mut self, window: &mut Window, cx: &mut App) {
        self.last_structural_key = None;
        self.last_content_key = None;
        self.last_overlay_active = false;
        self.last_rebuild_at = None;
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
    has_active_overlay: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let style = &theme.surface_style;
    if style.backdrop_mode != BackdropMode::Acrylic || style.blur_radius <= 0.5 {
        if cache.last_structural_key.is_some()
            || cache.last_content_key.is_some()
            || cache.current_image.is_some()
        {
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
    let focused_pane = active_tab
        .filter(|t| !t.is_plugin_view())
        .map(|t| t.focused_pane);

    let mut struct_hasher = FxHasher::default();
    let mut content_hasher = FxHasher::default();

    (vp_w.round() as u32).hash(&mut struct_hasher);
    (vp_h.round() as u32).hash(&mut struct_hasher);
    theme.theme_gen.hash(&mut struct_hasher);
    ((style.blur_radius * 10.0).round() as u32).hash(&mut struct_hasher);
    active_tab.map(|t| t.id.as_u64()).hash(&mut struct_hasher);
    active_tab
        .is_some_and(WorkspaceTab::is_plugin_view)
        .hash(&mut struct_hasher);
    focused_pane.map(PaneId::as_u64).hash(&mut struct_hasher);
    has_left_sidebar.hash(&mut struct_hasher);
    has_right_drawer.hash(&mut struct_hasher);
    has_bottom_bar.hash(&mut struct_hasher);

    for &(pane_id, _) in &leaves {
        pane_id.as_u64().hash(&mut struct_hasher);
        if let Some(pane_entity) = pane_views.get(&pane_id) {
            let pane = pane_entity.read(cx);
            let b = pane.bounds();
            let bx: f32 = b.origin.x.into();
            let by: f32 = b.origin.y.into();
            let bw: f32 = b.size.width.into();
            let bh: f32 = b.size.height.into();
            (bx.round() as i32).hash(&mut struct_hasher);
            (by.round() as i32).hash(&mut struct_hasher);
            (bw.round() as u32).hash(&mut struct_hasher);
            (bh.round() as u32).hash(&mut struct_hasher);
            let snap = pane.snapshot();
            snap.generation.hash(&mut content_hasher);
            snap.display_offset.hash(&mut content_hasher);
            snap.cursor.col.hash(&mut content_hasher);
            snap.cursor.row.hash(&mut content_hasher);
            snap.cursor.visible.hash(&mut content_hasher);
        }
    }

    let structural_key = struct_hasher.finish();
    let content_key = content_hasher.finish();
    let now = Instant::now();

    let structural_changed =
        cache.current_image.is_none() || cache.last_structural_key != Some(structural_key);
    let content_changed = cache.last_content_key != Some(content_key);
    let overlay_just_opened = has_active_overlay && !cache.last_overlay_active && content_changed;

    if !structural_changed && !overlay_just_opened {
        if !content_changed {
            cache.last_overlay_active = has_active_overlay;
            return;
        }
        let min_interval = if has_active_overlay {
            ACTIVE_OVERLAY_MIN_INTERVAL
        } else {
            IDLE_MIN_INTERVAL
        };
        if let Some(prev) = cache.last_rebuild_at
            && now.saturating_duration_since(prev) < min_interval
        {
            cache.last_overlay_active = has_active_overlay;
            return;
        }
    }

    let buf_w = (vp_w / DOWNSCALE_FACTOR)
        .round()
        .clamp(MIN_BUF_W as f32, MAX_BUF_W as f32) as u32;
    let buf_h = (vp_h / DOWNSCALE_FACTOR)
        .round()
        .clamp(MIN_BUF_H as f32, MAX_BUF_H as f32) as u32;
    let sx = buf_w as f32 / vp_w;
    let sy = buf_h as f32 / vp_h;
    let effective_scale = f32::midpoint(vp_w / buf_w as f32, vp_h / buf_h as f32);

    let bw = buf_w as usize;
    let bh = buf_h as usize;
    let c = &theme.palette.colors;
    let base_bg = c.bg;
    let chrome_rgb = c.surface.lerp(c.bg, 0.28);

    let mut rgb = vec![0u8; bw * bh * 3];
    // Subtle vertical atmospheric wash so sparse/empty panes still convey glass tonal depth.
    fill_vertical_gradient(
        &mut rgb,
        bw,
        bh,
        0,
        0,
        bw,
        bh,
        base_bg.lerp(c.surface, 0.035),
        base_bg,
    );

    // Top titlebar chrome strip with subtle active-tab accent rhythm.
    let tb_y1 = ((TITLEBAR_HEIGHT * sy).round() as usize).min(bh);
    fill_rect(&mut rgb, bw, bh, 0, 0, bw, tb_y1, chrome_rgb);
    if tb_y1 > 2 {
        let tab_x0 = ((72.0 * sx).round() as usize).min(bw);
        let tab_x1 = ((216.0 * sx).round() as usize).min(bw);
        if tab_x1 > tab_x0 {
            let tab_hi = c.elevated.lerp(c.accent, 0.14);
            fill_rect(&mut rgb, bw, bh, tab_x0, 1, tab_x1, tb_y1 - 1, tab_hi);
        }
    }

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
        let mid_y = tb_y1 + (sb_y0.saturating_sub(tb_y1)) / 2;
        fill_vertical_gradient(
            &mut rgb,
            bw,
            bh,
            0,
            tb_y1,
            bw,
            mid_y,
            c.surface.lerp(c.accent, 0.11),
            c.surface,
        );
        fill_vertical_gradient(&mut rgb, bw, bh, 0, mid_y, bw, sb_y0, c.surface, c.bg);
        if has_left_sidebar {
            let sb_w = ((240.0 * sx).round() as usize).min(bw);
            fill_rect(
                &mut rgb,
                bw,
                bh,
                0,
                tb_y1,
                sb_w,
                sb_y0,
                chrome_rgb.lerp(c.accent, 0.04),
            );
        }
    } else {
        let padding = style.terminal_padding;
        let term_bg = c.term_bg;
        let term_fg = c.term_fg;
        let ansi_rgb = &theme.ansi_rgb;
        let multi_pane = leaves.len() > 1;
        let split_divider = c.border.lerp(term_bg, 0.35);
        let focus_rim = term_bg.lerp(c.accent, 0.45);

        let mut saw_valid_pane_bounds = false;
        let mut min_px0 = bw;
        let mut max_px1 = 0usize;
        let mut min_py0 = bh;
        let mut max_py1 = 0usize;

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
            let has_valid_bounds = pb_w > 1.0 && pb_h > 1.0;
            if !has_valid_bounds {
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
            if has_valid_bounds {
                saw_valid_pane_bounds = true;
                min_px0 = min_px0.min(px0);
                max_px1 = max_px1.max(px1);
                min_py0 = min_py0.min(py0);
                max_py1 = max_py1.max(py1);
            }

            let is_focused = focused_pane == Some(pane_id);
            let pane_base_bg = if multi_pane && !is_focused && style.dim_unfocused_panes {
                term_bg.lerp(c.bg, 0.12)
            } else {
                term_bg
            };
            fill_vertical_gradient(
                &mut rgb,
                bw,
                bh,
                px0,
                py0,
                px1,
                py1,
                pane_base_bg.lerp(c.surface, 0.03),
                pane_base_bg,
            );

            let cell_w = metrics.cell_width.max(1.0);
            let line_h = metrics.line_height.max(1.0);
            let grid_left = origin_x + padding;
            let grid_top = origin_y + padding;
            let max_rows = (((ph - padding).max(0.0)) / line_h).ceil() as usize;
            let visible_rows = (snap.size.rows as usize).min(snap.rows.len()).min(max_rows);

            for (row_idx, row) in snap.rows.iter().take(visible_rows).enumerate() {
                let row_top = grid_top + row_idx as f32 * line_h;
                let ry0 = ((row_top * sy).floor() as i32).clamp(py0 as i32, py1 as i32) as usize;
                let ry1 = (((row_top + line_h) * sy).ceil() as i32).clamp(py0 as i32, py1 as i32)
                    as usize;
                if ry1 <= ry0 {
                    continue;
                }
                let glyph_ry0 = (((row_top + line_h * 0.15) * sy).floor() as i32)
                    .clamp(ry0 as i32, ry1 as i32) as usize;
                let glyph_ry1 = (((row_top + line_h * 0.85) * sy).ceil() as i32)
                    .clamp(glyph_ry0 as i32, ry1 as i32) as usize;

                for (col_idx, cell) in row.cells.iter().enumerate() {
                    let has_glyph = cell.ch != ' '
                        && cell.ch != '\0'
                        && !cell.flags.contains(CellFlags::HIDDEN);
                    let is_inverse = cell.flags.contains(CellFlags::INVERSE);
                    let has_explicit_bg = !cell.bg.is_default_bg();
                    if !has_glyph && !is_inverse && !has_explicit_bg {
                        continue;
                    }

                    let col_left = grid_left + col_idx as f32 * cell_w;
                    let cx0 =
                        ((col_left * sx).floor() as i32).clamp(px0 as i32, px1 as i32) as usize;
                    let cx1 = (((col_left + cell_w) * sx).ceil() as i32)
                        .clamp(px0 as i32, px1 as i32) as usize;
                    if cx1 <= cx0 {
                        continue;
                    }

                    let mut fg_rgb = resolve_packed_rgb(cell.fg, true, ansi_rgb, term_fg, term_bg);
                    let mut bg_rgb = resolve_packed_rgb(cell.bg, false, ansi_rgb, term_fg, term_bg);
                    if is_inverse {
                        std::mem::swap(&mut fg_rgb, &mut bg_rgb);
                    }

                    if has_explicit_bg || is_inverse {
                        fill_rect(&mut rgb, bw, bh, cx0, ry0, cx1, ry1, bg_rgb);
                    }

                    if has_glyph {
                        let is_block = matches!(cell.ch, '\u{2500}'..='\u{259F}');
                        let eff_weight = glyph_density_weight(cell.ch, cell.flags);
                        let painted = bg_rgb.lerp(fg_rgb, eff_weight);
                        if is_block {
                            fill_rect(&mut rgb, bw, bh, cx0, ry0, cx1, ry1, painted);
                        } else {
                            let gx0 = (((col_left + cell_w * 0.08) * sx).floor() as i32)
                                .clamp(cx0 as i32, cx1 as i32)
                                as usize;
                            let gx1 = (((col_left + cell_w * 0.92) * sx).ceil() as i32)
                                .clamp(gx0 as i32, cx1 as i32)
                                as usize;
                            let gy0 = glyph_ry0.min(ry1.saturating_sub(1));
                            let gy1 = glyph_ry1.max(gy0 + 1).min(ry1);
                            fill_rect(
                                &mut rgb,
                                bw,
                                bh,
                                gx0,
                                gy0,
                                gx1.max(gx0 + 1).min(cx1),
                                gy1,
                                painted,
                            );
                        }
                    }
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
                    fill_rect(
                        &mut rgb,
                        bw,
                        bh,
                        cx0,
                        cy0,
                        cx1,
                        cy1,
                        term_bg.lerp(c.cursor, 0.85),
                    );
                }
            }

            // Subtle split dividers and focused-pane accent rim in multi-pane layouts.
            if multi_pane && px1 > px0 + 1 && py1 > py0 + 1 {
                let rim = if is_focused && style.focus_glow {
                    focus_rim
                } else {
                    split_divider
                };
                fill_rect(&mut rgb, bw, bh, px0, py0, px1, py0 + 1, rim);
                fill_rect(&mut rgb, bw, bh, px0, py1 - 1, px1, py1, rim);
                fill_rect(&mut rgb, bw, bh, px0, py0, px0 + 1, py1, rim);
                fill_rect(&mut rgb, bw, bh, px1 - 1, py0, px1, py1, rim);
            }
        }

        // Paint docked chrome regions around the terminal pane bounds so floating modals/popovers
        // pick up realistic blurred sidebars, drawers, and accessory bars.
        if saw_valid_pane_bounds && min_px0 < max_px1 && min_py0 < max_py1 {
            let divider_rgb = c.border.lerp(chrome_rgb, 0.5);
            if has_left_sidebar && min_px0 > 0 {
                fill_rect(&mut rgb, bw, bh, 0, tb_y1, min_px0, sb_y0, chrome_rgb);
                let accent_band_h = ((sb_y0.saturating_sub(tb_y1)) / 6).max(1);
                let sidebar_wash = c.surface.lerp(c.accent, 0.12);
                fill_rect(
                    &mut rgb,
                    bw,
                    bh,
                    0,
                    tb_y1,
                    min_px0,
                    (tb_y1 + accent_band_h).min(sb_y0),
                    sidebar_wash,
                );
                // Subtle sidebar section header rhythm bands.
                let row_step = (28.0 * sy).round().max(6.0) as usize;
                let row_h = (6.0 * sy).round().max(2.0) as usize;
                let row_ink = chrome_rgb.lerp(c.text_muted, 0.16);
                let mut ry = tb_y1 + accent_band_h + row_step / 2;
                let pad_x = (12.0 * sx).round() as usize;
                let row_x1 = min_px0.saturating_sub(pad_x * 2);
                while ry + row_h < sb_y0 && row_x1 > pad_x {
                    fill_rect(&mut rgb, bw, bh, pad_x, ry, row_x1, ry + row_h, row_ink);
                    ry += row_step;
                }
                fill_rect(
                    &mut rgb,
                    bw,
                    bh,
                    min_px0 - 1,
                    tb_y1,
                    min_px0,
                    sb_y0,
                    divider_rgb,
                );
            }
            if has_right_drawer && max_px1 < bw {
                fill_rect(&mut rgb, bw, bh, max_px1, tb_y1, bw, sb_y0, chrome_rgb);
                fill_rect(
                    &mut rgb,
                    bw,
                    bh,
                    max_px1,
                    tb_y1,
                    (max_px1 + 1).min(bw),
                    sb_y0,
                    divider_rgb,
                );
            }
            if min_py0 > tb_y1 {
                fill_rect(
                    &mut rgb, bw, bh, min_px0, tb_y1, max_px1, min_py0, chrome_rgb,
                );
            }
            if max_py1 < sb_y0 {
                fill_rect(
                    &mut rgb, bw, bh, min_px0, max_py1, max_px1, sb_y0, chrome_rgb,
                );
            }
        }
    }

    let Some(img) = build_vibrant_backdrop_image_padded(
        buf_w,
        buf_h,
        &rgb,
        style.blur_radius,
        effective_scale,
        theme.palette.is_light,
    ) else {
        return;
    };

    if !cx.has_global::<WindowBackdropBlurMap>() {
        cx.set_global(WindowBackdropBlurMap::default());
    }
    let window_id = window.window_handle().window_id();
    let layer = BackdropBlurLayer {
        image: Some(Arc::clone(&img)),
        viewport_bounds: padded_viewport_bounds(vp_w, vp_h, buf_w, buf_h),
        blur_radius: style.blur_radius,
    };
    let replaced = cx
        .global_mut::<WindowBackdropBlurMap>()
        .set_window_layer(window_id, layer);
    if let Some(old) = replaced {
        let _ = window.drop_image(old);
    }

    cache.last_structural_key = Some(structural_key);
    cache.last_content_key = Some(content_key);
    cache.last_overlay_active = has_active_overlay;
    cache.last_rebuild_at = Some(now);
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
fn fill_vertical_gradient(
    rgb: &mut [u8],
    bw: usize,
    bh: usize,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    top: RgbColor,
    bot: RgbColor,
) {
    let x1 = x1.min(bw);
    let y1 = y1.min(bh);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let span = (y1 - y0).saturating_sub(1);
    for y in y0..y1 {
        let t = if span == 0 {
            0.0
        } else {
            (y - y0) as f32 / span as f32
        };
        let color = top.lerp(bot, t);
        let row_start = y * bw * 3;
        for x in x0..x1 {
            let idx = row_start + x * 3;
            rgb[idx] = color.r;
            rgb[idx + 1] = color.g;
            rgb[idx + 2] = color.b;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padded_viewport_bounds_maps_viewport_strictly_inside_padded_texels() {
        let vp_w = 1280.0f32;
        let vp_h = 800.0f32;
        let buf_w = 320u32;
        let buf_h = 200u32;
        let tex_w = vp_w / buf_w as f32;
        let tex_h = vp_h / buf_h as f32;

        let img_bounds = padded_viewport_bounds(vp_w, vp_h, buf_w, buf_h);
        let vp_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(vp_w), px(vp_h)));
        assert_eq!(vp_bounds.intersect(&img_bounds), vp_bounds);

        let img_x: f32 = img_bounds.origin.x.into();
        let img_y: f32 = img_bounds.origin.y.into();
        let img_w: f32 = img_bounds.size.width.into();
        let img_h: f32 = img_bounds.size.height.into();
        let padded_w = (buf_w + 2) as f32;
        let padded_h = (buf_h + 2) as f32;

        // Corner mapping: viewport (0, 0) -> (1, 1); viewport (vp_w, vp_h) -> (buf_w + 1, buf_h + 1).
        let u0 = ((0.0 - img_x) / img_w) * padded_w;
        let v0 = ((0.0 - img_y) / img_h) * padded_h;
        let u1 = ((vp_w - img_x) / img_w) * padded_w;
        let v1 = ((vp_h - img_y) / img_h) * padded_h;

        assert!((img_x + tex_w).abs() < 1e-4);
        assert!((img_y + tex_h).abs() < 1e-4);
        assert!((u0 - 1.0).abs() < 1e-4, "u0={u0}");
        assert!((v0 - 1.0).abs() < 1e-4, "v0={v0}");
        assert!((u1 - (buf_w as f32 + 1.0)).abs() < 1e-3, "u1={u1}");
        assert!((v1 - (buf_h as f32 + 1.0)).abs() < 1e-3, "v1={v1}");
    }

    #[test]
    fn padded_viewport_bounds_aligns_at_2x_downscale() {
        let vp_w = 1280.0f32;
        let vp_h = 800.0f32;
        let buf_w = (vp_w / DOWNSCALE_FACTOR)
            .round()
            .clamp(MIN_BUF_W as f32, MAX_BUF_W as f32) as u32;
        let buf_h = (vp_h / DOWNSCALE_FACTOR)
            .round()
            .clamp(MIN_BUF_H as f32, MAX_BUF_H as f32) as u32;
        assert_eq!(buf_w, 640);
        assert_eq!(buf_h, 400);

        let img_bounds = padded_viewport_bounds(vp_w, vp_h, buf_w, buf_h);
        let img_x: f32 = img_bounds.origin.x.into();
        let img_y: f32 = img_bounds.origin.y.into();
        let img_w: f32 = img_bounds.size.width.into();
        let img_h: f32 = img_bounds.size.height.into();
        assert!((img_x + 2.0).abs() < 1e-4);
        assert!((img_y + 2.0).abs() < 1e-4);
        assert!((img_w - (vp_w + 4.0)).abs() < 1e-3);
        assert!((img_h - (vp_h + 4.0)).abs() < 1e-3);
    }

    #[test]
    fn glyph_density_weight_ranks_visual_ink_density() {
        let block = glyph_density_weight('█', CellFlags::empty());
        let bold = glyph_density_weight('A', CellFlags::BOLD);
        let wide = glyph_density_weight('中', CellFlags::empty());
        let ascii = glyph_density_weight('a', CellFlags::empty());
        let punct = glyph_density_weight('.', CellFlags::empty());
        let dimmed = glyph_density_weight('a', CellFlags::DIM);

        assert!(block > bold);
        assert!(bold > wide);
        assert!(wide > ascii);
        assert!(ascii > punct);
        assert!(dimmed < ascii);
    }
}
