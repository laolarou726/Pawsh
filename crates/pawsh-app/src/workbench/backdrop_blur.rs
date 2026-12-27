//! Downsampled live workspace backdrop blur publisher for in-app frosted acrylic panels.
//!
//! Because GPUI 0.3 has no in-scene `backdrop-filter: blur()` shader, floating modals, popovers,
//! menus, toasts, and tooltips sample a per-window blurred snapshot registered in
//! [`pawsh_ui::WindowBackdropBlurMap`]. This module rasterizes a compact `1/4`-scale RGB
//! (`<= 320×200`) representation of the active terminal panes and window chrome, offloads the
//! linear-light dual-scale Gaussian box blur with vibrancy/luminosity equalization and a 1-texel
//! clamped border to GPUI's background executor with atomic generation cancellation, caches it
//! with split structural/content fingerprint hashes (cursor-blink invariant!) and adaptive
//! resize/content throttling, and immediately reclaims scratch buffers & GPU images on overlay
//! close or under [`pawsh_ui::BackdropQualityTier::Flat`].

use crate::terminal_pane::TerminalPaneView;
use crate::workbench::PawshWorkbench;
use crate::workbench::state::{WorkspaceTab, layout_leaves};
use gpui_kit::{
    App, Bounds, Context, Entity, Hsla, Pixels, RenderImage, Rgba, Task, Window, point, px, size,
};
use parking_lot::Mutex;
use pawsh_components::acrylic::{AcrylicBlurScratch, fill_rgb_rect, fill_rgb_vertical_gradient};
use pawsh_core::{
    BackdropMode, CellFlags, PackedColor, PaneId, RgbColor, RowFlags, TerminalRow,
    TerminalSnapshot, resolve_xterm_256,
};
use pawsh_ui::{
    BackdropBlurLayer, BackdropQualityTier, ChromeLayoutState, MACOS_TRAFFIC_LIGHT_INSET,
    NON_MACOS_LEFT_BRAND_INSET, ResolvedTheme, WindowBackdropBlurMap,
    clear_window_backdrop_surface_state,
};
use rustc_hash::FxHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const DOWNSCALE_FACTOR: f32 = 4.0;
const MIN_BUF_W: u32 = 96;
const MAX_BUF_W: u32 = 320;
const MIN_BUF_H: u32 = 64;
const MAX_BUF_H: u32 = 200;
const ACTIVE_OVERLAY_MIN_INTERVAL: Duration = Duration::from_millis(150);
const RESIZE_SETTLE_COOLDOWN: Duration = Duration::from_millis(150);

/// Computes the cursor-blink-invariant content fingerprint for a terminal pane snapshot.
///
/// Intentionally excludes `snap.cursor` so cursor blinking or caret motion never invalidates the
/// frosted backdrop blur behind open overlays.
#[inline]
#[must_use]
pub fn content_fingerprint(snap: &TerminalSnapshot) -> u64 {
    let mut hasher = FxHasher::default();
    snap.generation.hash(&mut hasher);
    snap.display_offset.hash(&mut hasher);
    hasher.finish()
}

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

#[inline]
fn hsla_to_rgb(color: Hsla) -> RgbColor {
    let rgba = Rgba::from(color);
    let to_u8 = |channel: f32| {
        let clamped = (channel.clamp(0.0, 1.0) * 255.0).round();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped finite sRGB channel in 0.0..=255.0 fits cleanly in u8"
        )]
        {
            clamped as u8
        }
    };
    RgbColor::new(to_u8(rgba.r), to_u8(rgba.g), to_u8(rgba.b))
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

/// Per-window cache preventing redundant blur recomputation on unrelated workbench redraws,
/// offloading CPU Gaussian blur to GPUI's background executor with reusable [`AcrylicBlurScratch`]
/// buffers, and reclaiming memory immediately when overlays close or under `Flat` tier.
#[derive(Default)]
pub struct BackdropBlurCache {
    last_structural_key: Option<u64>,
    last_content_key: Option<u64>,
    last_overlay_active: bool,
    last_rebuild_at: Option<Instant>,
    last_viewport_px: Option<(u32, u32)>,
    last_resize_at: Option<Instant>,
    current_buf_dims: (u32, u32),
    current_image: Option<Arc<RenderImage>>,
    scratch: Arc<Mutex<AcrylicBlurScratch>>,
    generation: Arc<AtomicU64>,
    pending_rebuild: bool,
    in_flight_task: Option<Task<()>>,
    resize_settle_task: Option<Task<()>>,
}

impl BackdropBlurCache {
    #[inline]
    fn has_retained_state(&self) -> bool {
        self.last_structural_key.is_some()
            || self.last_content_key.is_some()
            || self.current_image.is_some()
            || self.in_flight_task.is_some()
            || self.resize_settle_task.is_some()
            || self.last_overlay_active
            || self
                .scratch
                .try_lock()
                .is_some_and(|s| s.dimensions() != (0, 0))
    }

    /// Cancels any in-flight background blur, clears cached keys, scratch buffers & image, and
    /// removes the window entry from [`WindowBackdropBlurMap`], freeing the GPU atlas tile.
    pub fn clear(&mut self, window: &mut Window, cx: &mut App) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.in_flight_task = None;
        self.resize_settle_task = None;
        self.pending_rebuild = false;
        self.last_structural_key = None;
        self.last_content_key = None;
        self.last_overlay_active = false;
        self.last_rebuild_at = None;
        self.last_viewport_px = None;
        self.last_resize_at = None;
        self.current_buf_dims = (0, 0);
        if let Some(mut scratch) = self.scratch.try_lock() {
            scratch.clear_buffers();
        }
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

/// Removes a window's blurred backdrop entry and DWM surface dedup state when the window closes.
pub fn remove_window_backdrop_blur(window: &mut Window, cx: &mut App) {
    let window_id = window.window_handle().window_id();
    clear_window_backdrop_surface_state(window_id);
    if cx.has_global::<WindowBackdropBlurMap>()
        && let Some(old) = cx
            .global_mut::<WindowBackdropBlurMap>()
            .remove_window_layer(window_id)
    {
        let _ = window.drop_image(old);
    }
}

#[inline]
fn f32_to_u32_clamped(v: f32, min: u32, max: u32) -> u32 {
    if !v.is_finite() {
        return min;
    }
    let clamped = v.clamp(min as f32, max as f32);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "value is finite and clamped into non-negative u32 range [min, max]"
    )]
    {
        clamped as u32
    }
}

#[inline]
fn f32_to_i32_clamped(v: f32) -> i32 {
    if !v.is_finite() {
        return 0;
    }
    let clamped = f64::from(v).clamp(f64::from(i32::MIN), f64::from(i32::MAX));
    #[expect(
        clippy::cast_possible_truncation,
        reason = "value is finite and clamped strictly within i32 bounds via exact f64 bounds"
    )]
    {
        clamped as i32
    }
}

#[inline]
fn f32_to_usize_clamped(v: f32, min: usize, max: usize) -> usize {
    let hi = max.max(min);
    if !v.is_finite() || v <= 0.0 {
        return min;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "value is finite and non-negative; output is clamped into [min, max]"
    )]
    let raw = v as usize;
    raw.clamp(min, hi)
}

/// Rebuilds and publishes the downsampled blurred workspace snapshot asynchronously when acrylic
/// mode is active and the viewport, theme, blur radius, or visible pane content changed.
#[allow(
    clippy::too_many_arguments,
    reason = "backdrop blur sync threads cache, theme, active tab, pane map, chrome flags, quality tier, and GPUI context"
)]
pub fn sync_window_backdrop_blur<S: std::hash::BuildHasher>(
    cache: &mut BackdropBlurCache,
    theme: &ResolvedTheme,
    active_tab: Option<&WorkspaceTab>,
    pane_views: &HashMap<PaneId, Entity<TerminalPaneView>, S>,
    has_left_sidebar: bool,
    has_right_drawer: bool,
    has_bottom_bar: bool,
    chrome_layout: ChromeLayoutState,
    quality_tier: BackdropQualityTier,
    has_active_overlay: bool,
    window: &mut Window,
    cx: &mut Context<PawshWorkbench>,
) {
    let style = &theme.surface_style;
    if style.backdrop_mode != BackdropMode::Acrylic
        || style.blur_radius <= 0.5
        || quality_tier == BackdropQualityTier::Flat
        || !has_active_overlay
    {
        // Reclaim scratch buffers, cancel in-flight blur tasks, and drop GPU atlas tiles as soon
        // as overlays close or quality drops to `Flat` (`LowEnd`/`Minimal`/`Off`/High Contrast).
        if cache.has_retained_state() {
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

    let vp_w_u32 = f32_to_u32_clamped(vp_w.round(), 0, u32::MAX);
    let vp_h_u32 = f32_to_u32_clamped(vp_h.round(), 0, u32::MAX);
    let now = Instant::now();

    // Interactive resize settle cooldown: reuse the previous blurred snapshot smoothly stretched
    // to the new viewport bounds during drag-resize instead of running CPU blur per resize pixel.
    if cache.current_image.is_some()
        && let Some(prev_vp) = cache.last_viewport_px
        && prev_vp != (vp_w_u32, vp_h_u32)
    {
        cache.last_viewport_px = Some((vp_w_u32, vp_h_u32));
        cache.last_resize_at = Some(now);
        cache.last_overlay_active = true;
        if cache.current_buf_dims.0 > 0
            && cache.current_buf_dims.1 > 0
            && let Some(img) = &cache.current_image
            && cx.has_global::<WindowBackdropBlurMap>()
        {
            let window_id = window.window_handle().window_id();
            let layer = BackdropBlurLayer {
                image: Some(Arc::clone(img)),
                viewport_bounds: padded_viewport_bounds(
                    vp_w,
                    vp_h,
                    cache.current_buf_dims.0,
                    cache.current_buf_dims.1,
                ),
                blur_radius: style.blur_radius,
            };
            let _ = cx
                .global_mut::<WindowBackdropBlurMap>()
                .set_window_layer(window_id, layer);
        }
        cache.resize_settle_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RESIZE_SETTLE_COOLDOWN).await;
            let _ = this.update(cx, |wb, cx| {
                wb.chrome.backdrop_blur_cache.resize_settle_task = None;
                cx.notify();
            });
        }));
        return;
    }
    if cache.current_image.is_some()
        && let Some(resized_at) = cache.last_resize_at
        && now.saturating_duration_since(resized_at) < RESIZE_SETTLE_COOLDOWN
    {
        cache.last_overlay_active = true;
        return;
    }

    let leaves = active_tab
        .filter(|t| !t.is_plugin_view())
        .map_or_default(|t| layout_leaves(&t.layout));
    let focused_pane = active_tab
        .filter(|t| !t.is_plugin_view())
        .map(|t| t.focused_pane);

    let scale = theme.ui_scale();
    let cm = chrome_layout.metrics();

    let mut struct_hasher = FxHasher::default();
    let mut content_hasher = FxHasher::default();

    vp_w_u32.hash(&mut struct_hasher);
    vp_h_u32.hash(&mut struct_hasher);
    theme.theme_gen.hash(&mut struct_hasher);
    scale.percent().hash(&mut struct_hasher);
    quality_tier.hash(&mut struct_hasher);
    f32_to_u32_clamped((style.blur_radius * 10.0).round(), 0, u32::MAX).hash(&mut struct_hasher);
    active_tab.map(|t| t.id.as_u64()).hash(&mut struct_hasher);
    active_tab
        .is_some_and(WorkspaceTab::is_plugin_view)
        .hash(&mut struct_hasher);
    focused_pane.map(PaneId::as_u64).hash(&mut struct_hasher);
    has_left_sidebar.hash(&mut struct_hasher);
    has_right_drawer.hash(&mut struct_hasher);
    has_bottom_bar.hash(&mut struct_hasher);
    chrome_layout.hash(&mut struct_hasher);

    for &(pane_id, _) in &leaves {
        pane_id.as_u64().hash(&mut struct_hasher);
        if let Some(pane_entity) = pane_views.get(&pane_id) {
            let pane = pane_entity.read(cx);
            let b = pane.bounds();
            let bx: f32 = b.origin.x.into();
            let by: f32 = b.origin.y.into();
            let bw: f32 = b.size.width.into();
            let bh: f32 = b.size.height.into();
            f32_to_i32_clamped(bx.round()).hash(&mut struct_hasher);
            f32_to_i32_clamped(by.round()).hash(&mut struct_hasher);
            f32_to_u32_clamped(bw.round(), 0, u32::MAX).hash(&mut struct_hasher);
            f32_to_u32_clamped(bh.round(), 0, u32::MAX).hash(&mut struct_hasher);
            let snap = pane.snapshot();
            // Cursor blink/position intentionally excluded so blinking cursors never bust blur!
            content_fingerprint(snap).hash(&mut content_hasher);
        }
    }

    let structural_key = struct_hasher.finish();
    let content_key = content_hasher.finish();

    let structural_changed =
        cache.current_image.is_none() || cache.last_structural_key != Some(structural_key);
    let content_changed = cache.last_content_key != Some(content_key);
    let overlay_just_opened = !cache.last_overlay_active;

    if !structural_changed && !overlay_just_opened && !cache.pending_rebuild {
        // Under `BalancedLite`, capture once when the overlay opens and skip live content updates.
        if quality_tier == BackdropQualityTier::BalancedLite || !content_changed {
            cache.last_overlay_active = true;
            return;
        }
        if let Some(prev) = cache.last_rebuild_at
            && now.saturating_duration_since(prev) < ACTIVE_OVERLAY_MIN_INTERVAL
        {
            cache.last_overlay_active = true;
            return;
        }
    }

    let Some(mut scratch_guard) = cache.scratch.try_lock() else {
        // Background blur is already running on the reusable scratch buffer; coalesce cleanly.
        cache.pending_rebuild = true;
        cache.last_overlay_active = true;
        return;
    };

    let buf_w = f32_to_u32_clamped((vp_w / DOWNSCALE_FACTOR).round(), MIN_BUF_W, MAX_BUF_W);
    let buf_h = f32_to_u32_clamped((vp_h / DOWNSCALE_FACTOR).round(), MIN_BUF_H, MAX_BUF_H);
    let sx = buf_w as f32 / vp_w;
    let sy = buf_h as f32 / vp_h;
    let effective_scale = f32::midpoint(vp_w / buf_w as f32, vp_h / buf_h as f32);

    let bw = buf_w as usize;
    let bh = buf_h as usize;
    let c = &theme.palette.colors;
    let base_bg = c.bg;
    let chrome_rgb = hsla_to_rgb(theme.chrome_bg);

    let Some(rgb) = scratch_guard.prepare_rgb(buf_w, buf_h) else {
        return;
    };
    // Subtle vertical atmospheric wash so sparse/empty panes still convey glass tonal depth.
    fill_vertical_gradient(
        rgb,
        bw,
        bh,
        0,
        0,
        bw,
        bh,
        base_bg.lerp(c.surface, 0.035),
        base_bg,
    );

    let top_chrome_h = scale.to_px_f32(chrome_layout.top_chrome_height(has_bottom_bar));
    let bottom_chrome_h = scale.to_px_f32(chrome_layout.bottom_chrome_height(has_bottom_bar));
    let tab_x0_px = if cfg!(target_os = "macos") {
        MACOS_TRAFFIC_LIGHT_INSET
    } else {
        scale.to_px_f32(NON_MACOS_LEFT_BRAND_INSET)
    };
    let tab_x1_px = tab_x0_px + scale.to_px_f32(cm.tab_default_pitch);
    let tb_y1 = f32_to_usize_clamped((top_chrome_h * sy).round(), 0, bh);
    if tb_y1 > 0 {
        fill_rect(rgb, bw, bh, 0, 0, bw, tb_y1, chrome_rgb);
        if tb_y1 > 2 && !chrome_layout.swap_bars && chrome_layout.show_tab_bar {
            let tab_x0 = f32_to_usize_clamped((tab_x0_px * sx).round(), 0, bw);
            let tab_x1 = f32_to_usize_clamped((tab_x1_px * sx).round(), 0, bw);
            if tab_x1 > tab_x0 {
                let tab_hi = c.elevated.lerp(c.accent, 0.14);
                fill_rect(rgb, bw, bh, tab_x0, 1, tab_x1, tb_y1 - 1, tab_hi);
            }
        }
    }

    // Bottom chrome strip (status bar normally, tab bar when swapped).
    let sb_y0 = bh.saturating_sub(f32_to_usize_clamped((bottom_chrome_h * sy).round(), 0, bh));
    if sb_y0 < bh {
        fill_rect(rgb, bw, bh, 0, sb_y0, bw, bh, chrome_rgb);
        if bh - sb_y0 > 2 && chrome_layout.titlebar_at_bottom() {
            let tab_x0 = f32_to_usize_clamped((tab_x0_px * sx).round(), 0, bw);
            let tab_x1 = f32_to_usize_clamped((tab_x1_px * sx).round(), 0, bw);
            if tab_x1 > tab_x0 {
                let tab_hi = c.elevated.lerp(c.accent, 0.14);
                fill_rect(rgb, bw, bh, tab_x0, sb_y0 + 1, tab_x1, bh - 1, tab_hi);
            }
        }
    }

    let is_plugin_tab = active_tab.is_some_and(WorkspaceTab::is_plugin_view);
    if is_plugin_tab {
        let mid_y = tb_y1 + (sb_y0.saturating_sub(tb_y1)) / 2;
        fill_vertical_gradient(
            rgb,
            bw,
            bh,
            0,
            tb_y1,
            bw,
            mid_y,
            c.surface.lerp(c.accent, 0.11),
            c.surface,
        );
        fill_vertical_gradient(rgb, bw, bh, 0, mid_y, bw, sb_y0, c.surface, c.bg);
        if has_left_sidebar {
            let sb_w =
                f32_to_usize_clamped((scale.to_px_f32(cm.sidebar_default_w) * sx).round(), 0, bw);
            fill_rect(
                rgb,
                bw,
                bh,
                0,
                tb_y1,
                sb_w,
                sb_y0,
                chrome_rgb.lerp(c.accent, 0.04),
            );
        }
        if has_right_drawer {
            let rd_w =
                f32_to_usize_clamped((scale.to_px_f32(cm.sidebar_default_w) * sx).round(), 0, bw);
            fill_rect(
                rgb,
                bw,
                bh,
                bw.saturating_sub(rd_w),
                tb_y1,
                bw,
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
                    point(px(0.0), px(top_chrome_h)),
                    size(
                        px(vp_w),
                        px((vp_h - top_chrome_h - bottom_chrome_h).max(1.0)),
                    ),
                );
            }

            let origin_x: f32 = pb.origin.x.into();
            let origin_y: f32 = pb.origin.y.into();
            let pw: f32 = pb.size.width.into();
            let ph: f32 = pb.size.height.into();

            let px0 = f32_to_usize_clamped((origin_x * sx).floor(), 0, bw);
            let py0 = f32_to_usize_clamped((origin_y * sy).floor(), 0, bh);
            let px1 = f32_to_usize_clamped(((origin_x + pw) * sx).ceil(), 0, bw);
            let py1 = f32_to_usize_clamped(((origin_y + ph) * sy).ceil(), 0, bh);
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
                rgb,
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
            let max_rows =
                f32_to_usize_clamped((((ph - padding).max(0.0)) / line_h).ceil(), 0, usize::MAX);
            let visible_rows = (snap.size.rows as usize).min(snap.rows.len()).min(max_rows);

            for (row_idx, row) in snap.rows.iter().take(visible_rows).enumerate() {
                let row_top = grid_top + row_idx as f32 * line_h;
                let ry0 = f32_to_usize_clamped((row_top * sy).floor(), py0, py1);
                let ry1 = f32_to_usize_clamped(((row_top + line_h) * sy).ceil(), py0, py1);
                if ry1 <= ry0 {
                    continue;
                }
                rasterize_terminal_row(
                    rgb, bw, bh, row, px0, px1, ry0, ry1, row_top, line_h, grid_left, cell_w, sx,
                    sy, ansi_rgb, term_fg, term_bg,
                );
            }

            // Subtle split dividers and focused-pane accent rim in multi-pane layouts.
            if multi_pane && px1 > px0 + 1 && py1 > py0 + 1 {
                let rim = if is_focused && style.focus_glow {
                    focus_rim
                } else {
                    split_divider
                };
                fill_rect(rgb, bw, bh, px0, py0, px1, py0 + 1, rim);
                fill_rect(rgb, bw, bh, px0, py1 - 1, px1, py1, rim);
                fill_rect(rgb, bw, bh, px0, py0, px0 + 1, py1, rim);
                fill_rect(rgb, bw, bh, px1 - 1, py0, px1, py1, rim);
            }
        }

        // Paint docked chrome regions around the terminal pane bounds so floating modals/popovers
        // pick up realistic blurred sidebars, drawers, and accessory bars.
        if saw_valid_pane_bounds && min_px0 < max_px1 && min_py0 < max_py1 {
            let divider_rgb = c.border.lerp(chrome_rgb, 0.5);
            if has_left_sidebar && min_px0 > 0 {
                fill_rect(rgb, bw, bh, 0, tb_y1, min_px0, sb_y0, chrome_rgb);
                let accent_band_h = ((sb_y0.saturating_sub(tb_y1)) / 6).max(1);
                let sidebar_wash = c.surface.lerp(c.accent, 0.12);
                fill_rect(
                    rgb,
                    bw,
                    bh,
                    0,
                    tb_y1,
                    min_px0,
                    (tb_y1 + accent_band_h).min(sb_y0),
                    sidebar_wash,
                );
                // Subtle sidebar section header rhythm bands.
                let row_step = f32_to_usize_clamped((28.0 * sy).round(), 6, usize::MAX);
                let row_h = f32_to_usize_clamped((6.0 * sy).round(), 2, usize::MAX);
                let row_ink = chrome_rgb.lerp(c.text_muted, 0.16);
                let mut ry = tb_y1 + accent_band_h + row_step / 2;
                let pad_x = f32_to_usize_clamped((12.0 * sx).round(), 0, usize::MAX);
                let row_x1 = min_px0.saturating_sub(pad_x * 2);
                while ry + row_h < sb_y0 && row_x1 > pad_x {
                    fill_rect(rgb, bw, bh, pad_x, ry, row_x1, ry + row_h, row_ink);
                    ry += row_step;
                }
                fill_rect(rgb, bw, bh, min_px0 - 1, tb_y1, min_px0, sb_y0, divider_rgb);
            }
            if has_right_drawer && max_px1 < bw {
                fill_rect(rgb, bw, bh, max_px1, tb_y1, bw, sb_y0, chrome_rgb);
                fill_rect(
                    rgb,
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
                fill_rect(rgb, bw, bh, min_px0, tb_y1, max_px1, min_py0, chrome_rgb);
            }
            if max_py1 < sb_y0 {
                fill_rect(rgb, bw, bh, min_px0, max_py1, max_px1, sb_y0, chrome_rgb);
            }
        }
    }

    drop(scratch_guard);

    cache.last_structural_key = Some(structural_key);
    cache.last_content_key = Some(content_key);
    cache.last_viewport_px = Some((vp_w_u32, vp_h_u32));
    cache.last_overlay_active = true;
    cache.last_rebuild_at = Some(now);
    cache.pending_rebuild = false;

    let job_gen = cache
        .generation
        .fetch_add(1, Ordering::AcqRel)
        .wrapping_add(1);
    let scratch_bg = Arc::clone(&cache.scratch);
    let gen_bg = Arc::clone(&cache.generation);
    let blur_radius = style.blur_radius;
    let is_light = theme.palette.is_light;
    let win_handle = window.window_handle();
    let target_bounds = padded_viewport_bounds(vp_w, vp_h, buf_w, buf_h);

    // Offload the dual-scale Gaussian blur + vibrancy packing to GPUI's background executor so
    // the UI thread never blocks on CPU blur.
    cache.in_flight_task = Some(cx.spawn(async move |this, cx| {
        let scratch_for_bg = Arc::clone(&scratch_bg);
        let gen_for_bg = Arc::clone(&gen_bg);
        let built = cx
            .background_executor()
            .spawn(async move {
                if gen_for_bg.load(Ordering::Acquire) != job_gen {
                    return None;
                }
                let mut scratch = scratch_for_bg.lock();
                if gen_for_bg.load(Ordering::Acquire) != job_gen {
                    return None;
                }
                let img =
                    scratch.build_vibrant_from_rgb_padded(blur_radius, effective_scale, is_light);
                if gen_for_bg.load(Ordering::Acquire) != job_gen {
                    scratch.clear_buffers();
                    return None;
                }
                img
            })
            .await;

        let _ = win_handle.update(cx, |_, window, cx| {
            let _ = this.update(cx, |wb, cx| {
                let c = &mut wb.chrome.backdrop_blur_cache;
                if c.generation.load(Ordering::Acquire) != job_gen || !c.last_overlay_active {
                    if let Some(stale) = built {
                        let _ = window.drop_image(stale);
                    }
                    if !c.last_overlay_active
                        && let Some(mut s) = c.scratch.try_lock()
                    {
                        s.clear_buffers();
                    }
                    return;
                }
                c.in_flight_task = None;
                if let Some(img) = built {
                    if !cx.has_global::<WindowBackdropBlurMap>() {
                        cx.set_global(WindowBackdropBlurMap::default());
                    }
                    let window_id = window.window_handle().window_id();
                    let layer = BackdropBlurLayer {
                        image: Some(Arc::clone(&img)),
                        viewport_bounds: target_bounds,
                        blur_radius,
                    };
                    let replaced = cx
                        .global_mut::<WindowBackdropBlurMap>()
                        .set_window_layer(window_id, layer);
                    if let Some(old) = replaced {
                        let _ = window.drop_image(old);
                    }
                    c.current_image = Some(img);
                    c.current_buf_dims = (buf_w, buf_h);
                    cx.notify();
                } else if c.pending_rebuild {
                    cx.notify();
                }
            });
        });
    }));
}

/// Rasterizes one terminal row into the downsampled RGB8 backdrop buffer:
/// - Skips completely blank rows in O(1) (`!HAS_EXPLICIT_BG && last_visible_col.is_none()`).
/// - Coalesces adjacent explicit/inverse background spans into single [`fill_rgb_rect`] fills.
/// - Clamps glyph rasterization strictly to `0..=last_visible_col` and coalesces consecutive
///   block-drawing glyphs with identical painted RGB.
#[allow(
    clippy::too_many_arguments,
    reason = "row rasterizer threads RGB buffer dimensions, clipped bounds, scaling, and terminal palette"
)]
fn rasterize_terminal_row(
    rgb: &mut [u8],
    bw: usize,
    bh: usize,
    row: &TerminalRow,
    px0: usize,
    px1: usize,
    ry0: usize,
    ry1: usize,
    row_top: f32,
    line_h: f32,
    grid_left: f32,
    cell_w: f32,
    sx: f32,
    sy: f32,
    ansi_rgb: &[RgbColor; 16],
    term_fg: RgbColor,
    term_bg: RgbColor,
) {
    let has_row_bg = row.row_flags.contains(RowFlags::HAS_EXPLICIT_BG);
    let visible_end = row
        .last_visible_col
        .map_or(0, |last| (last as usize + 1).min(row.cells.len()));

    if !has_row_bg && visible_end == 0 {
        return;
    }

    // Pass 1: coalesce adjacent explicit/inverse background spans across the row.
    if has_row_bg {
        let mut active_span: Option<(usize, usize, RgbColor)> = None;
        for (col_idx, cell) in row.cells.iter().enumerate() {
            let is_inverse = cell.flags.contains(CellFlags::INVERSE);
            let has_explicit_bg = !cell.bg.is_default_bg();
            if !is_inverse && !has_explicit_bg {
                if let Some((sx0, sx1, color)) = active_span.take() {
                    fill_rect(rgb, bw, bh, sx0, ry0, sx1, ry1, color);
                }
                continue;
            }

            let col_left = grid_left + col_idx as f32 * cell_w;
            let cx0 = f32_to_usize_clamped((col_left * sx).floor(), px0, px1);
            let cx1 = f32_to_usize_clamped(((col_left + cell_w) * sx).ceil(), px0, px1);
            if cx1 <= cx0 {
                continue;
            }

            let bg_rgb = if is_inverse {
                resolve_packed_rgb(cell.fg, true, ansi_rgb, term_fg, term_bg)
            } else {
                resolve_packed_rgb(cell.bg, false, ansi_rgb, term_fg, term_bg)
            };

            if let Some((sx0, sx1, color)) = active_span {
                if color == bg_rgb && cx0 <= sx1 {
                    active_span = Some((sx0, sx1.max(cx1), color));
                } else {
                    fill_rect(rgb, bw, bh, sx0, ry0, sx1, ry1, color);
                    active_span = Some((cx0, cx1, bg_rgb));
                }
            } else {
                active_span = Some((cx0, cx1, bg_rgb));
            }
        }
        if let Some((sx0, sx1, color)) = active_span {
            fill_rect(rgb, bw, bh, sx0, ry0, sx1, ry1, color);
        }
    }

    if visible_end == 0 {
        return;
    }

    // Pass 2: paint visible glyphs strictly within `0..visible_end` (`0..=last_visible_col`).
    let glyph_ry0 = f32_to_usize_clamped(((row_top + line_h * 0.15) * sy).floor(), ry0, ry1);
    let glyph_ry1 = f32_to_usize_clamped(((row_top + line_h * 0.85) * sy).ceil(), glyph_ry0, ry1);
    let gy0 = glyph_ry0.min(ry1.saturating_sub(1));
    let gy1 = glyph_ry1.max(gy0 + 1).min(ry1);

    let mut block_span: Option<(usize, usize, RgbColor)> = None;
    for (col_idx, cell) in row.cells[..visible_end].iter().enumerate() {
        let has_glyph =
            cell.ch != ' ' && cell.ch != '\0' && !cell.flags.contains(CellFlags::HIDDEN);
        if !has_glyph {
            if let Some((bx0, bx1, color)) = block_span.take() {
                fill_rect(rgb, bw, bh, bx0, ry0, bx1, ry1, color);
            }
            continue;
        }

        let col_left = grid_left + col_idx as f32 * cell_w;
        let cx0 = f32_to_usize_clamped((col_left * sx).floor(), px0, px1);
        let cx1 = f32_to_usize_clamped(((col_left + cell_w) * sx).ceil(), px0, px1);
        if cx1 <= cx0 {
            continue;
        }

        let is_inverse = cell.flags.contains(CellFlags::INVERSE);
        let mut fg_rgb = resolve_packed_rgb(cell.fg, true, ansi_rgb, term_fg, term_bg);
        let mut bg_rgb = if has_row_bg {
            resolve_packed_rgb(cell.bg, false, ansi_rgb, term_fg, term_bg)
        } else {
            term_bg
        };
        if is_inverse {
            std::mem::swap(&mut fg_rgb, &mut bg_rgb);
        }

        let eff_weight = glyph_density_weight(cell.ch, cell.flags);
        let painted = bg_rgb.lerp(fg_rgb, eff_weight);
        if matches!(cell.ch, '\u{2500}'..='\u{259F}') {
            if let Some((bx0, bx1, color)) = block_span {
                if color == painted && cx0 <= bx1 {
                    block_span = Some((bx0, bx1.max(cx1), color));
                } else {
                    fill_rect(rgb, bw, bh, bx0, ry0, bx1, ry1, color);
                    block_span = Some((cx0, cx1, painted));
                }
            } else {
                block_span = Some((cx0, cx1, painted));
            }
        } else {
            if let Some((bx0, bx1, color)) = block_span.take() {
                fill_rect(rgb, bw, bh, bx0, ry0, bx1, ry1, color);
            }
            let gx0 = f32_to_usize_clamped(((col_left + cell_w * 0.08) * sx).floor(), cx0, cx1);
            let gx1 = f32_to_usize_clamped(((col_left + cell_w * 0.92) * sx).ceil(), gx0, cx1);
            fill_rect(
                rgb,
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
    if let Some((bx0, bx1, color)) = block_span {
        fill_rect(rgb, bw, bh, bx0, ry0, bx1, ry1, color);
    }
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

#[allow(
    clippy::too_many_arguments,
    reason = "thin RGB gradient fill wrapper forwards flat rectangle coordinates and endpoint colors"
)]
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
    fill_rgb_vertical_gradient(
        rgb,
        bw,
        bh,
        x0,
        y0,
        x1,
        y1,
        [top.r, top.g, top.b],
        [bot.r, bot.g, bot.b],
    );
}

#[allow(
    clippy::too_many_arguments,
    reason = "thin RGB rect fill wrapper forwards flat buffer dimensions, rect bounds, and color"
)]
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
    fill_rgb_rect(rgb, bw, bh, x0, y0, x1, y1, [color.r, color.g, color.b]);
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
    fn padded_viewport_bounds_aligns_at_4x_downscale() {
        let vp_w = 1280.0f32;
        let vp_h = 800.0f32;
        let buf_w = f32_to_u32_clamped((vp_w / DOWNSCALE_FACTOR).round(), MIN_BUF_W, MAX_BUF_W);
        let buf_h = f32_to_u32_clamped((vp_h / DOWNSCALE_FACTOR).round(), MIN_BUF_H, MAX_BUF_H);
        assert_eq!(buf_w, 320);
        assert_eq!(buf_h, 200);

        let img_bounds = padded_viewport_bounds(vp_w, vp_h, buf_w, buf_h);
        let img_x: f32 = img_bounds.origin.x.into();
        let img_y: f32 = img_bounds.origin.y.into();
        let img_w: f32 = img_bounds.size.width.into();
        let img_h: f32 = img_bounds.size.height.into();
        assert!((img_x + 4.0).abs() < 1e-4);
        assert!((img_y + 4.0).abs() < 1e-4);
        assert!((img_w - (vp_w + 8.0)).abs() < 1e-3);
        assert!((img_h - (vp_h + 8.0)).abs() < 1e-3);
    }

    #[test]
    fn content_fingerprint_is_invariant_to_cursor_blink_and_position() {
        use pawsh_core::{CursorState, TerminalSize};

        let mut snap = TerminalSnapshot::blank(TerminalSize::new(80, 24));
        snap.generation = 42;
        snap.display_offset = 0;
        snap.cursor = CursorState {
            col: 5,
            row: 10,
            visible: true,
            ..CursorState::default()
        };
        let fp_visible = content_fingerprint(&snap);

        // Cursor blink off & position change MUST NOT change content fingerprint.
        snap.cursor.visible = false;
        assert_eq!(content_fingerprint(&snap), fp_visible);
        snap.cursor.col = 30;
        snap.cursor.row = 12;
        snap.cursor.visible = true;
        assert_eq!(content_fingerprint(&snap), fp_visible);

        // Actual PTY generation or scrollback offset change MUST invalidate fingerprint.
        snap.generation = 43;
        assert_ne!(content_fingerprint(&snap), fp_visible);
        snap.generation = 42;
        snap.display_offset = 5;
        assert_ne!(content_fingerprint(&snap), fp_visible);
    }

    #[gpui_kit::test]
    fn cache_reclaims_scratch_buffers_and_map_entry_on_clear(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::{AppContext as _, IntoElement, Render};

        struct DummyWin;
        impl Render for DummyWin {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                gpui_kit::div()
            }
        }

        let win = cx.open_window(size(px(640.0), px(400.0)), |_, _| DummyWin);
        cx.update_window(win.into(), |_, window, cx| {
            let mut cache = BackdropBlurCache::default();
            {
                let mut scratch = cache.scratch.lock();
                assert!(scratch.prepare_rgb(320, 200).is_some());
                assert_eq!(scratch.dimensions(), (320, 200));
            }
            cache.last_overlay_active = true;
            assert!(cache.has_retained_state());

            cache.clear(window, cx);
            assert!(!cache.has_retained_state());
            assert_eq!(cache.scratch.lock().dimensions(), (0, 0));
            assert!(cache.current_image.is_none());
        })
        .unwrap();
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

    #[test]
    fn rasterize_terminal_row_skips_blank_clamps_visible_and_coalesces_bg_spans() {
        use pawsh_core::{CompactCell, PackedColor};

        let bw = 40usize;
        let bh = 10usize;
        let base_bg = RgbColor::new(10, 20, 30);
        let term_fg = RgbColor::new(220, 220, 220);
        let ansi_rgb = [RgbColor::new(128, 128, 128); 16];
        let mut rgb = vec![0u8; bw * bh * 3];
        fill_rect(&mut rgb, bw, bh, 0, 0, bw, bh, base_bg);
        let baseline = rgb.clone();

        // 1. Completely blank row (!HAS_EXPLICIT_BG && last_visible_col == None) -> untouched buffer.
        let blank_row = TerminalRow::blank(8, 1);
        rasterize_terminal_row(
            &mut rgb, bw, bh, &blank_row, 0, bw, 0, bh, 0.0, 10.0, 0.0, 5.0, 1.0, 1.0, &ansi_rgb,
            term_fg, base_bg,
        );
        assert_eq!(rgb, baseline);

        // 2. Coalesced explicit background across cols 1..=3 + visible glyph at col 1 only.
        let mut cells = vec![CompactCell::blank(); 8].into_boxed_slice();
        let custom_bg = RgbColor::new(200, 40, 60);
        for cell in &mut cells[1..=3] {
            cell.bg = PackedColor::rgb(custom_bg);
        }
        cells[1].ch = '█';
        let styled_row = TerminalRow {
            generation: 2,
            content_hash: 2,
            cells,
            extras: None,
            row_flags: RowFlags::HAS_EXPLICIT_BG,
            last_visible_col: Some(1),
        };
        rasterize_terminal_row(
            &mut rgb,
            bw,
            bh,
            &styled_row,
            0,
            bw,
            0,
            bh,
            0.0,
            10.0,
            0.0,
            5.0,
            1.0,
            1.0,
            &ansi_rgb,
            term_fg,
            base_bg,
        );

        // Col 0 (x = 2) remains base_bg.
        let px_at = |x: usize, y: usize| -> [u8; 3] {
            let i = (y * bw + x) * 3;
            [rgb[i], rgb[i + 1], rgb[i + 2]]
        };
        assert_eq!(px_at(2, 5), [base_bg.r, base_bg.g, base_bg.b]);
        // Cols 2..=3 (x = 12, 17) painted with coalesced custom_bg.
        assert_eq!(px_at(12, 5), [custom_bg.r, custom_bg.g, custom_bg.b]);
        assert_eq!(px_at(17, 5), [custom_bg.r, custom_bg.g, custom_bg.b]);
        // Col 4+ (x = 22) untouched beyond explicit bg & last_visible_col.
        assert_eq!(px_at(22, 5), [base_bg.r, base_bg.g, base_bg.b]);
        // Col 1 (x = 7) painted with block glyph blended toward term_fg.
        assert_ne!(px_at(7, 5), [custom_bg.r, custom_bg.g, custom_bg.b]);
    }
}
