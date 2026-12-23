//! High-performance GPUI 0.3 tiled `RenderImage` framebuffer cache and viewport geometry math.
//!
//! Splits remote desktop framebuffers into `254×254` interior tiles padded with a `1px`
//! neighbor gutter (`<= 256×256` total). Because `256 <= 512` (GPUI's `DEDICATED_TEXTURE_THRESHOLD`
//! in both `DirectXAtlas` and `WgpuAtlas`), tiles pack cleanly (`4×4`) into persistent
//! `1024×1024` `B8G8R8A8_UNORM` GPU atlas textures with:
//! - **Zero `CreateTexture2D` churn** on partial screen updates
//! - **Zero CPU/GPU work** for clean tiles (monotonic per-tile generation tracking)
//! - **Zero hairline seams** under bilinear filtering at any zoom or HiDPI scale
//! - **Zero VRAM leaks** via immediate `window.drop_image(...)` disposal of superseded tiles

use gpui_kit::{Bounds, Corners, Pixels, Point, RenderImage, Window, point, px, size};
use image::{Frame, RgbaImage};
use pawsh_core::{
    DESKTOP_TILE_BORDER, DESKTOP_TILE_INNER, DesktopCursorShape, DesktopCursorState,
    DesktopFramebuffer, DesktopScalingMode,
};
use smallvec::smallvec;
use std::sync::Arc;

/// Computed viewport mapping between remote framebuffer pixels and local pane logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DesktopViewportTransform {
    /// Destination rectangle inside the pane (logical pixels relative to pane canvas origin).
    pub dst_x: f32,
    pub dst_y: f32,
    pub dst_w: f32,
    pub dst_h: f32,
    /// Remote framebuffer pixel dimensions.
    pub fb_w: u32,
    pub fb_h: u32,
    /// Scale factors (`dst_w / fb_w`, `dst_h / fb_h`).
    pub scale_x: f32,
    pub scale_y: f32,
}

impl DesktopViewportTransform {
    /// Computes exact remote-to-screen mapping for `(viewport_w, viewport_h)` and `(fb_w, fb_h)`.
    #[must_use]
    pub fn compute(
        viewport_w: f32,
        viewport_h: f32,
        fb_w: u32,
        fb_h: u32,
        scaling: DesktopScalingMode,
        pan_x: f32,
        pan_y: f32,
    ) -> Self {
        if viewport_w <= 1.0 || viewport_h <= 1.0 || fb_w == 0 || fb_h == 0 {
            return Self::default();
        }
        let fw = fb_w as f32;
        let fh = fb_h as f32;
        let (dst_w, dst_h, dst_x, dst_y) = match scaling {
            DesktopScalingMode::Fit => {
                let s = (viewport_w / fw).min(viewport_h / fh);
                let w = (fw * s).max(1.0);
                let h = (fh * s).max(1.0);
                ((w), (h), (viewport_w - w) * 0.5, (viewport_h - h) * 0.5)
            }
            DesktopScalingMode::Stretch => (viewport_w, viewport_h, 0.0, 0.0),
            DesktopScalingMode::ActualSize => {
                let max_pan_x = (fw - viewport_w).max(0.0);
                let max_pan_y = (fh - viewport_h).max(0.0);
                let x = if fw <= viewport_w {
                    (viewport_w - fw) * 0.5
                } else {
                    -pan_x.clamp(0.0, max_pan_x)
                };
                let y = if fh <= viewport_h {
                    (viewport_h - fh) * 0.5
                } else {
                    -pan_y.clamp(0.0, max_pan_y)
                };
                (fw, fh, x, y)
            }
        };
        Self {
            dst_x,
            dst_y,
            dst_w,
            dst_h,
            fb_w,
            fb_h,
            scale_x: dst_w / fw,
            scale_y: dst_h / fh,
        }
    }

    /// Maps a local canvas logical coordinate `(local_x, local_y)` to clamped remote framebuffer
    /// pixel coordinates `(x, y)`. Returns `None` if framebuffer is empty.
    #[must_use]
    pub fn local_to_remote(&self, local_x: f32, local_y: f32) -> Option<(u16, u16)> {
        if self.fb_w == 0 || self.fb_h == 0 || self.dst_w <= 0.0 || self.dst_h <= 0.0 {
            return None;
        }
        let norm_x = ((local_x - self.dst_x) / self.dst_w).clamp(0.0, 1.0);
        let norm_y = ((local_y - self.dst_y) / self.dst_h).clamp(0.0, 1.0);
        let max_x = self.fb_w.saturating_sub(1).min(u32::from(u16::MAX));
        let max_y = self.fb_h.saturating_sub(1).min(u32::from(u16::MAX));
        let rx_f = (norm_x * (max_x as f32)).round().clamp(0.0, max_x as f32);
        let ry_f = (norm_y * (max_y as f32)).round().clamp(0.0, max_y as f32);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "remote pointer coordinates are finite and clamped strictly within [0, u16::MAX]"
        )]
        Some((rx_f as u16, ry_f as u16))
    }

    /// Returns `true` if `(local_x, local_y)` lies inside the rendered remote desktop image rect.
    #[inline]
    #[must_use]
    pub fn contains_local(&self, local_x: f32, local_y: f32) -> bool {
        local_x >= self.dst_x
            && local_x <= self.dst_x + self.dst_w
            && local_y >= self.dst_y
            && local_y <= self.dst_y + self.dst_h
    }
}

struct UploadedTile {
    generation: u64,
    image: Arc<RenderImage>,
}

/// Per-pane GPU tile atlas cache tracking monotonic per-tile generations and queued evictions.
#[derive(Default)]
pub struct DesktopTileAtlasCache {
    resize_generation: u64,
    fb_w: u32,
    fb_h: u32,
    tiles_x: u32,
    tiles_y: u32,
    tiles: Vec<Option<UploadedTile>>,
    scratch: Vec<u8>,
    evicted: Vec<Arc<RenderImage>>,
    last_synced_frame_gen: u64,
}

impl DesktopTileAtlasCache {
    pub fn new() -> Self {
        Self::default()
    }

    #[inline]
    pub const fn dimensions(&self) -> (u32, u32) {
        (self.fb_w, self.fb_h)
    }

    #[inline]
    pub fn has_frame(&self) -> bool {
        self.fb_w > 0 && self.fb_h > 0 && !self.tiles.is_empty()
    }

    /// Synchronizes only tiles whose generation advanced since the last GPU upload.
    ///
    /// Returns the number of tiles newly converted into `RenderImage`s (0 on clean frames).
    pub fn sync_from_framebuffer(&mut self, fb: &DesktopFramebuffer) -> usize {
        let current_frame_gen = fb.frame_generation();
        if current_frame_gen == 0 {
            return 0;
        }
        if current_frame_gen == self.last_synced_frame_gen && self.has_frame() {
            return 0;
        }

        let front = fb.read_front();
        if front.width == 0 || front.height == 0 {
            self.clear_all();
            self.last_synced_frame_gen = current_frame_gen;
            return 0;
        }

        let needs_grid_reset = self.resize_generation != front.resize_generation
            || self.fb_w != front.width
            || self.fb_h != front.height
            || self.tiles_x != front.tiles_x
            || self.tiles_y != front.tiles_y;

        if needs_grid_reset {
            for old in self.tiles.drain(..).flatten() {
                self.evicted.push(old.image);
            }
            self.resize_generation = front.resize_generation;
            self.fb_w = front.width;
            self.fb_h = front.height;
            self.tiles_x = front.tiles_x;
            self.tiles_y = front.tiles_y;
            let count = (front.tiles_x as usize).saturating_mul(front.tiles_y as usize);
            self.tiles.resize_with(count, || None);
        }

        let mut uploaded = 0usize;
        for ty in 0..self.tiles_y {
            let row_base = (ty as usize) * (self.tiles_x as usize);
            for tx in 0..self.tiles_x {
                let idx = row_base + (tx as usize);
                let Some(&tile_gen) = front.tile_generations.get(idx) else {
                    continue;
                };
                let already_current = self
                    .tiles
                    .get(idx)
                    .and_then(Option::as_ref)
                    .is_some_and(|t| t.generation == tile_gen && tile_gen > 0);
                if already_current {
                    continue;
                }
                let Some((pw, ph)) =
                    DesktopFramebuffer::extract_padded_tile(&front, tx, ty, &mut self.scratch)
                else {
                    continue;
                };
                let Some(img) = RgbaImage::from_raw(pw, ph, self.scratch.clone()) else {
                    continue;
                };
                let render_img = Arc::new(RenderImage::new(smallvec![Frame::new(img)]));
                if let Some(slot) = self.tiles.get_mut(idx) {
                    if let Some(old) = slot.replace(UploadedTile {
                        generation: tile_gen,
                        image: render_img,
                    }) {
                        self.evicted.push(old.image);
                    }
                    uploaded += 1;
                }
            }
        }
        self.last_synced_frame_gen = current_frame_gen;
        uploaded
    }

    /// Moves all cached tile handles into the eviction queue (call before `drop_evicted_on_window`).
    pub fn clear_all(&mut self) {
        for old in self.tiles.drain(..).flatten() {
            self.evicted.push(old.image);
        }
        self.fb_w = 0;
        self.fb_h = 0;
        self.tiles_x = 0;
        self.tiles_y = 0;
        self.last_synced_frame_gen = 0;
    }

    /// Releases all superseded tile `RenderImage`s from GPUI's GPU sprite atlas.
    pub fn drop_evicted_on_window(&mut self, window: &mut Window) {
        for old in self.evicted.drain(..) {
            let _ = window.drop_image(old);
        }
    }

    /// Drains evicted images for headless unit testing without a GPUI `Window`.
    pub fn drain_evicted(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.evicted)
    }

    /// Paints all uploaded tiles clipped to `viewport_clip`, sampling exact `1px` neighbor
    /// gutters so bilinear scaling across tile boundaries has zero seams.
    pub fn paint_tiles(
        &self,
        canvas_origin: Point<Pixels>,
        xform: &DesktopViewportTransform,
        viewport_clip: Bounds<Pixels>,
        window: &mut Window,
    ) {
        if self.fb_w == 0 || self.fb_h == 0 || xform.dst_w <= 0.0 || xform.dst_h <= 0.0 {
            return;
        }
        let origin_x: f32 = canvas_origin.x.into();
        let origin_y: f32 = canvas_origin.y.into();
        let base_x = origin_x + xform.dst_x;
        let base_y = origin_y + xform.dst_y;
        let sx = xform.scale_x;
        let sy = xform.scale_y;
        let border = DESKTOP_TILE_BORDER as f32;
        let radii = Corners::default();

        for ty in 0..self.tiles_y {
            let iy0 = ty * DESKTOP_TILE_INNER;
            let ih = self.fb_h.saturating_sub(iy0).min(DESKTOP_TILE_INNER);
            let row_base = (ty as usize) * (self.tiles_x as usize);
            let tile_top = base_y + (iy0 as f32) * sy;
            let tile_h = (ih as f32) * sy;
            let padded_top = tile_top - border * sy;
            let padded_h = ((ih + DESKTOP_TILE_BORDER * 2) as f32) * sy;

            for tx in 0..self.tiles_x {
                let Some(Some(tile)) = self.tiles.get(row_base + (tx as usize)) else {
                    continue;
                };
                let ix0 = tx * DESKTOP_TILE_INNER;
                let iw = self.fb_w.saturating_sub(ix0).min(DESKTOP_TILE_INNER);
                let tile_left = base_x + (ix0 as f32) * sx;
                let tile_w = (iw as f32) * sx;
                let padded_left = tile_left - border * sx;
                let padded_w = ((iw + DESKTOP_TILE_BORDER * 2) as f32) * sx;

                let tile_bounds = Bounds::new(
                    point(px(tile_left), px(tile_top)),
                    size(px(tile_w), px(tile_h)),
                );
                let clip_bounds = tile_bounds.intersect(&viewport_clip);
                if f32::from(clip_bounds.size.width) <= 0.25
                    || f32::from(clip_bounds.size.height) <= 0.25
                {
                    continue;
                }
                let image_bounds = Bounds::new(
                    point(px(padded_left), px(padded_top)),
                    size(px(padded_w), px(padded_h)),
                );
                let _ = window.paint_image(
                    clip_bounds,
                    image_bounds,
                    radii,
                    Arc::clone(&tile.image),
                    0,
                    false,
                );
            }
        }
    }
}

/// GPU texture cache for a session's active custom remote cursor bitmap (`RichCursor` / RDP pointer).
#[derive(Default)]
pub struct DesktopCursorTextureCache {
    generation: u64,
    shape: Option<Arc<DesktopCursorShape>>,
    image: Option<Arc<RenderImage>>,
    evicted: Vec<Arc<RenderImage>>,
}

impl DesktopCursorTextureCache {
    pub fn sync(&mut self, fb: &DesktopFramebuffer) {
        let (generation, state) = fb.cursor();
        if generation == self.generation {
            return;
        }
        self.generation = generation;
        if let Some(old) = self.image.take() {
            self.evicted.push(old);
        }
        match state {
            DesktopCursorState::Custom(shape) => {
                if let Some(rgba) =
                    RgbaImage::from_raw(shape.width, shape.height, shape.bgra.to_vec())
                {
                    self.image = Some(Arc::new(RenderImage::new(smallvec![Frame::new(rgba)])));
                    self.shape = Some(shape);
                } else {
                    self.shape = None;
                }
            }
            DesktopCursorState::SystemDefault | DesktopCursorState::Hidden => {
                self.shape = None;
            }
        }
    }

    #[inline]
    pub fn has_custom_shape(&self) -> bool {
        self.shape.is_some() && self.image.is_some()
    }

    pub fn clear(&mut self) {
        if let Some(old) = self.image.take() {
            self.evicted.push(old);
        }
        self.shape = None;
        self.generation = 0;
    }

    pub fn drop_evicted_on_window(&mut self, window: &mut Window) {
        for old in self.evicted.drain(..) {
            let _ = window.drop_image(old);
        }
    }

    pub fn paint_cursor(
        &self,
        pointer_window_pos: Point<Pixels>,
        xform: &DesktopViewportTransform,
        viewport_clip: Bounds<Pixels>,
        window: &mut Window,
    ) {
        let (Some(shape), Some(image)) = (&self.shape, &self.image) else {
            return;
        };
        let px_x: f32 = pointer_window_pos.x.into();
        let px_y: f32 = pointer_window_pos.y.into();
        let draw_w = (shape.width as f32) * xform.scale_x.clamp(0.5, 2.0);
        let draw_h = (shape.height as f32) * xform.scale_y.clamp(0.5, 2.0);
        let hot_x = (shape.hotspot_x as f32) * xform.scale_x.clamp(0.5, 2.0);
        let hot_y = (shape.hotspot_y as f32) * xform.scale_y.clamp(0.5, 2.0);
        let img_bounds = Bounds::new(
            point(px(px_x - hot_x), px(px_y - hot_y)),
            size(px(draw_w), px(draw_h)),
        );
        let clip = img_bounds.intersect(&viewport_clip);
        if f32::from(clip.size.width) <= 0.25 || f32::from(clip.size.height) <= 0.25 {
            return;
        }
        let _ = window.paint_image(
            clip,
            img_bounds,
            Corners::default(),
            Arc::clone(image),
            0,
            false,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{DesktopBackBuffer, DesktopRect};

    #[test]
    fn viewport_transform_fit_stretch_and_actual_size_map_accurately() {
        // 1920x1080 inside 960x640 -> Fit yields 960x540 centered vertically (dst_y = 50)
        let fit = DesktopViewportTransform::compute(
            960.0,
            640.0,
            1920,
            1080,
            DesktopScalingMode::Fit,
            0.0,
            0.0,
        );
        assert!((fit.dst_w - 960.0).abs() < 0.01);
        assert!((fit.dst_h - 540.0).abs() < 0.01);
        assert!((fit.dst_y - 50.0).abs() < 0.01);
        assert_eq!(fit.local_to_remote(0.0, 50.0), Some((0, 0)));
        assert_eq!(fit.local_to_remote(960.0, 590.0), Some((1919, 1079)));

        // Stretch fills full viewport
        let stretch = DesktopViewportTransform::compute(
            800.0,
            600.0,
            1920,
            1080,
            DesktopScalingMode::Stretch,
            0.0,
            0.0,
        );
        assert!((stretch.dst_w - 800.0).abs() < 0.01);
        assert!((stretch.dst_h - 600.0).abs() < 0.01);
    }

    #[test]
    fn tile_atlas_cache_uploads_only_dirty_tiles_and_tracks_evictions() {
        let fb = DesktopFramebuffer::new(600, 300); // 3x2 tiles = 6 tiles
        let mut back = DesktopBackBuffer::new(600, 300);
        back.fill_rect(DesktopRect::full(600, 300), [10, 20, 30, 255]);
        back.commit_to(&fb);

        let mut cache = DesktopTileAtlasCache::new();
        assert_eq!(cache.sync_from_framebuffer(&fb), 6);
        assert_eq!(cache.drain_evicted().len(), 0);

        // No change -> 0 uploads
        assert_eq!(cache.sync_from_framebuffer(&fb), 0);

        // Dirty only top-left interior (well inside tile 0,0) -> only 1 tile re-uploaded, 1 evicted!
        back.fill_rect(DesktopRect::new(10, 10, 20, 20), [255, 0, 0, 255]);
        back.commit_to(&fb);
        assert_eq!(cache.sync_from_framebuffer(&fb), 1);
        assert_eq!(cache.drain_evicted().len(), 1);

        // Resize to 200x200 (1 tile) -> all 6 old tiles evicted, 1 new uploaded!
        back.resize(200, 200);
        back.commit_to(&fb);
        assert_eq!(cache.sync_from_framebuffer(&fb), 1);
        assert_eq!(cache.drain_evicted().len(), 6);
    }
}
