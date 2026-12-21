//! GPU inline terminal graphics texture cache and cell-coordinate compositing (`P2.4`).
//!
//! Converts decoded straight-alpha RGBA8 [`InlineImageData`] buffers from `pawsh-term` into
//! GPUI 0.3 straight-BGRA8 [`RenderImage`] GPU atlas textures with a bounded LRU cache keyed
//! by `(image_id, content_revision)`. Evicted textures are returned to [`TerminalCanvas::paint`]
//! so `window.drop_image(...)` releases GPU sprite-atlas memory promptly.
//!
//! Zero overhead when no inline images are active (`placements.is_empty()` fast path).

use std::num::NonZeroUsize;
use std::sync::{Arc, OnceLock};

use gpui::{
    Bounds, Corners, Image, ImageFormat, Pixels, RenderImage, SvgRenderer, Window, point, px, size,
};
use lru::LruCache;
use pawsh_core::{
    InlineImageData, MAX_INLINE_IMAGE_BYTES, VisibleImagePlacement, validate_image_dimensions,
};

/// Default maximum number of cached GPU `RenderImage` textures per terminal pane.
pub const DEFAULT_GPU_TEXTURE_CACHE_CAP: usize = 64;

/// Default maximum decoded pixel bytes cached as GPU textures per terminal pane (`64 MiB`).
pub const DEFAULT_GPU_TEXTURE_CACHE_BYTES: usize = 64 * 1024 * 1024;

/// Pure floating-point rectangle in logical pixels used for exact layout and viewport clipping.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImageRectF32 {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl ImageRectF32 {
    #[inline]
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Returns the intersection of `self` and `other`, or `None` if disjoint/empty.
    #[inline]
    pub fn intersect(self, other: Self) -> Option<Self> {
        let left = self.x.max(other.x);
        let top = self.y.max(other.y);
        let right = (self.x + self.width).min(other.x + other.width);
        let bottom = (self.y + self.height).min(other.y + other.height);
        let width = right - left;
        let height = bottom - top;
        if width > 0.0 && height > 0.0 {
            Some(Self {
                x: left,
                y: top,
                width,
                height,
            })
        } else {
            None
        }
    }

    #[inline]
    pub fn to_gpui_bounds(self) -> Bounds<Pixels> {
        Bounds::new(
            point(px(self.x), px(self.y)),
            size(px(self.width), px(self.height)),
        )
    }
}

/// Computed screen-space clipping and full-texture mapping rectangles for one visible placement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ComputedImageDraw {
    /// Visible clipped destination bounds inside the terminal grid viewport.
    pub clip_bounds: ImageRectF32,
    /// Full unclipped texture mapping rectangle passed as `image_bounds` to `window.paint_image`.
    ///
    /// GPUI automatically derives exact sub-tile UV coordinates from `clip_bounds.intersect(&image_bounds)`,
    /// enabling both scrollback top/bottom clipping and Kitty source crop (`x, y, w, h`) without
    /// duplicating GPU textures.
    pub image_bounds: ImageRectF32,
    pub z_index: i32,
}

impl ComputedImageDraw {
    #[inline]
    pub const fn is_behind_text(&self) -> bool {
        self.z_index < 0
    }
}

/// Frame-ready inline image placement coupled with its uploaded GPU [`RenderImage`].
#[derive(Clone, Debug)]
pub struct PreparedInlineImage {
    pub draw: ComputedImageDraw,
    pub render_image: Arc<RenderImage>,
}

/// Converts packed straight-alpha RGBA8 pixels into straight-alpha BGRA8 byte order
/// (matching GPUI 0.3's `RenderImage` / `PolychromeSprite` atlas layout).
#[must_use]
pub fn rgba_to_bgra(rgba: &[u8]) -> Vec<u8> {
    let mut bgra = Vec::with_capacity(rgba.len());
    for px_rgba in rgba.as_chunks::<4>().0 {
        bgra.push(px_rgba[2]);
        bgra.push(px_rgba[1]);
        bgra.push(px_rgba[0]);
        bgra.push(px_rgba[3]);
    }
    bgra
}

/// Shared lazy `SvgRenderer` required by `gpui::Image::to_image_data` (unused for PNG decoding;
/// performs zero font loading unless an SVG is rendered).
fn shared_svg_renderer() -> SvgRenderer {
    static RENDERER: OnceLock<SvgRenderer> = OnceLock::new();
    RENDERER
        .get_or_init(|| SvgRenderer::new(Arc::new(())))
        .clone()
}

#[inline]
fn crc32_ieee(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320u32 & mask);
        }
    }
    !crc
}

#[inline]
fn adler32_update(s1: &mut u32, s2: &mut u32, bytes: &[u8]) {
    const MOD: u32 = 65_521;
    for chunk in bytes.chunks(5_552) {
        for &b in chunk {
            *s1 += u32::from(b);
            *s2 += *s1;
        }
        *s1 %= MOD;
        *s2 %= MOD;
    }
}

fn append_png_chunk(out: &mut Vec<u8>, chunk_type: [u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(&chunk_type);
    out.extend_from_slice(data);
    let crc = crc32_ieee(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// Encodes packed RGBA8 pixels into a zero-compression stored-DEFLATE PNG buffer in O(N) time.
fn encode_stored_rgba_png(width_px: u32, height_px: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let expected = validate_image_dimensions(width_px, height_px)?;
    if rgba.len() != expected {
        return None;
    }

    let w = width_px as usize;
    let h = height_px as usize;
    let row_bytes = w * 4;
    let raw_len = h.checked_mul(row_bytes + 1)?;
    let num_blocks = raw_len.div_ceil(65_535).max(1);

    // Build zlib stream using uncompressed stored DEFLATE blocks (no compression CPU cost).
    let mut idat = Vec::with_capacity(2 + raw_len + num_blocks * 5 + 4);
    idat.push(0x78);
    idat.push(0x01);

    let mut s1 = 1u32;
    let mut s2 = 0u32;
    let mut remaining = raw_len;
    let mut block_remaining = 0usize;

    let mut emit_raw = |slice: &[u8]| {
        adler32_update(&mut s1, &mut s2, slice);
        let mut off = 0usize;
        while off < slice.len() {
            if block_remaining == 0 {
                let take = remaining.min(65_535);
                let is_final = u8::from(take == remaining);
                idat.push(is_final);
                let len16 = take as u16;
                idat.extend_from_slice(&len16.to_le_bytes());
                idat.extend_from_slice(&(!len16).to_le_bytes());
                block_remaining = take;
            }
            let n = (slice.len() - off).min(block_remaining);
            idat.extend_from_slice(&slice[off..off + n]);
            off += n;
            block_remaining -= n;
            remaining -= n;
        }
    };

    for y in 0..h {
        emit_raw(&[0u8]); // PNG filter 0 (None)
        let row_start = y * row_bytes;
        emit_raw(&rgba[row_start..row_start + row_bytes]);
    }
    let adler = (s2 << 16) | s1;
    idat.extend_from_slice(&adler.to_be_bytes());

    let mut png = Vec::with_capacity(8 + 25 + 12 + idat.len() + 12);
    png.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&width_px.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height_px.to_be_bytes());
    ihdr[8] = 8; // bit depth 8
    ihdr[9] = 6; // color type RGBA
    append_png_chunk(&mut png, *b"IHDR", &ihdr);
    append_png_chunk(&mut png, *b"IDAT", &idat);
    append_png_chunk(&mut png, *b"IEND", &[]);
    Some(png)
}

/// Converts packed straight-alpha RGBA8 pixels into a GPUI 0.3 straight-BGRA8 [`RenderImage`].
#[must_use]
pub fn rgba_to_render_image(
    width_px: u32,
    height_px: u32,
    rgba: &[u8],
) -> Option<Arc<RenderImage>> {
    let png = encode_stored_rgba_png(width_px, height_px, rgba)?;
    let gpui_img = Image::from_bytes(ImageFormat::Png, png);
    gpui_img.to_image_data(shared_svg_renderer()).ok()
}

struct CachedGpuTexture {
    render_image: Arc<RenderImage>,
    byte_len: usize,
}

/// Bounded per-pane LRU cache of GPUI [`RenderImage`] textures keyed by `(image_id, content_revision)`.
pub struct InlineGraphicsTextureCache {
    cache: LruCache<(u32, u64), CachedGpuTexture>,
    used_bytes: usize,
    max_bytes: usize,
    evicted: Vec<Arc<RenderImage>>,
}

impl Default for InlineGraphicsTextureCache {
    fn default() -> Self {
        Self::new(
            DEFAULT_GPU_TEXTURE_CACHE_CAP,
            DEFAULT_GPU_TEXTURE_CACHE_BYTES,
        )
    }
}

impl InlineGraphicsTextureCache {
    /// Creates a new bounded GPU texture cache capped by both entry count and decoded byte budget.
    pub fn new(max_entries: usize, max_bytes: usize) -> Self {
        let cap = NonZeroUsize::new(max_entries.max(1)).expect("non-zero capacity");
        Self {
            cache: LruCache::new(cap),
            used_bytes: 0,
            max_bytes,
            evicted: Vec::new(),
        }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.cache.is_empty()
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.cache.len()
    }

    #[inline]
    pub const fn used_bytes(&self) -> usize {
        self.used_bytes
    }

    #[inline]
    pub const fn max_bytes(&self) -> usize {
        self.max_bytes
    }

    #[inline]
    pub fn has_evicted(&self) -> bool {
        !self.evicted.is_empty()
    }

    /// Drains evicted [`RenderImage`] handles so the caller can release them with `window.drop_image(...)`.
    pub fn drain_evicted(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.evicted)
    }

    /// Clears all cached textures and queues them for GPU atlas disposal via [`Self::drain_evicted`].
    pub fn clear(&mut self) {
        while let Some((_, entry)) = self.cache.pop_lru() {
            self.evicted.push(entry.render_image);
        }
        self.used_bytes = 0;
    }

    /// Looks up `(image.id, image.content_revision)` in the LRU cache, uploading and caching
    /// a new straight-BGRA8 [`RenderImage`] on miss while evicting LRU entries as needed.
    pub fn get_or_upload(&mut self, image: &InlineImageData) -> Option<Arc<RenderImage>> {
        let key = image.cache_key();
        if let Some(hit) = self.cache.get(&key) {
            return Some(Arc::clone(&hit.render_image));
        }

        let needed = image.byte_len();
        if needed == 0 || needed > MAX_INLINE_IMAGE_BYTES || needed > self.max_bytes {
            return None;
        }

        // Remove any superseded revision of the same `image.id` before checking byte budget.
        let stale_keys: Vec<(u32, u64)> = self
            .cache
            .iter()
            .filter_map(|(&(id, rev), _)| {
                (id == image.id && rev != image.content_revision).then_some((id, rev))
            })
            .collect();
        for stale in stale_keys {
            if let Some(old) = self.cache.pop(&stale) {
                self.used_bytes = self.used_bytes.saturating_sub(old.byte_len);
                self.evicted.push(old.render_image);
            }
        }

        while self.used_bytes.saturating_add(needed) > self.max_bytes {
            let Some((_, old)) = self.cache.pop_lru() else {
                break;
            };
            self.used_bytes = self.used_bytes.saturating_sub(old.byte_len);
            self.evicted.push(old.render_image);
        }

        let render_image = rgba_to_render_image(image.width_px, image.height_px, &image.rgba)?;
        if let Some((_, displaced)) = self.cache.push(
            key,
            CachedGpuTexture {
                render_image: Arc::clone(&render_image),
                byte_len: needed,
            },
        ) {
            self.used_bytes = self.used_bytes.saturating_sub(displaced.byte_len);
            self.evicted.push(displaced.render_image);
        }
        self.used_bytes = self.used_bytes.saturating_add(needed);
        Some(render_image)
    }
}

/// Computes exact screen-space `clip_bounds` and `image_bounds` for a [`VisibleImagePlacement`],
/// aligned to terminal grid cells with `preserve_aspect_ratio`, sub-cell pixel offsets,
/// Kitty source crop projection, and top/bottom/side viewport clipping.
#[must_use]
pub fn compute_image_draw_geometry(
    placement: &VisibleImagePlacement,
    grid_left: f32,
    effective_grid_top: f32,
    viewport_clip: ImageRectF32,
    cell_width: f32,
    line_height: f32,
) -> Option<ComputedImageDraw> {
    if cell_width <= 0.0
        || line_height <= 0.0
        || placement.cols == 0
        || placement.rows == 0
        || placement.source_rect.width == 0
        || placement.source_rect.height == 0
        || placement.image.width_px == 0
        || placement.image.height_px == 0
    {
        return None;
    }

    let box_x = grid_left + (placement.col as f32) * cell_width + (placement.pixel_offset_x as f32);
    let box_y = effective_grid_top
        + (placement.viewport_row as f32) * line_height
        + (placement.pixel_offset_y as f32);
    let box_w = (placement.cols as f32) * cell_width;
    let box_h = (placement.rows as f32) * line_height;

    let src_w = placement.source_rect.width as f32;
    let src_h = placement.source_rect.height as f32;

    let (dest_w, dest_h) = if placement.preserve_aspect_ratio {
        let scale = (box_w / src_w).min(box_h / src_h);
        (src_w * scale, src_h * scale)
    } else {
        (box_w, box_h)
    };
    if dest_w <= 0.5 || dest_h <= 0.5 {
        return None;
    }

    let dest_rect = ImageRectF32::new(box_x, box_y, dest_w, dest_h);
    let clip_bounds = dest_rect.intersect(viewport_clip)?;
    if clip_bounds.width <= 0.5 || clip_bounds.height <= 0.5 {
        return None;
    }

    // Map `[src_x..src_x+src_w, src_y..src_y+src_h]` of the full `image.width_px × image.height_px`
    // texture directly onto `dest_rect` so GPUI's sub-tile UV projection crops cleanly.
    let img_w = placement.image.width_px as f32;
    let img_h = placement.image.height_px as f32;
    let full_w = dest_w * (img_w / src_w);
    let full_h = dest_h * (img_h / src_h);
    let full_x = box_x - ((placement.source_rect.x as f32) / src_w) * dest_w;
    let full_y = box_y - ((placement.source_rect.y as f32) / src_h) * dest_h;

    Some(ComputedImageDraw {
        clip_bounds,
        image_bounds: ImageRectF32::new(full_x, full_y, full_w, full_h),
        z_index: placement.z_index,
    })
}

/// Resolves and uploads all visible inline image placements for the current canvas frame.
///
/// Fast path: returns immediately with zero allocations when `placements.is_empty()`.
#[allow(clippy::too_many_arguments)]
pub fn prepare_inline_images(
    placements: &[VisibleImagePlacement],
    cache: &mut InlineGraphicsTextureCache,
    grid_left: f32,
    effective_grid_top: f32,
    viewport_clip: ImageRectF32,
    cell_width: f32,
    line_height: f32,
) -> Vec<PreparedInlineImage> {
    if placements.is_empty() {
        return Vec::new();
    }
    let mut prepared = Vec::with_capacity(placements.len());
    for placement in placements {
        let Some(draw) = compute_image_draw_geometry(
            placement,
            grid_left,
            effective_grid_top,
            viewport_clip,
            cell_width,
            line_height,
        ) else {
            continue;
        };
        let Some(render_image) = cache.get_or_upload(&placement.image) else {
            continue;
        };
        prepared.push(PreparedInlineImage { draw, render_image });
    }
    prepared
}

/// Composites prepared inline images for the requested z-layer (`behind_text`: `z_index < 0`
/// vs foreground `z_index >= 0`) onto `window`.
pub fn paint_inline_images(
    prepared: &[PreparedInlineImage],
    behind_text: bool,
    window: &mut Window,
) {
    if prepared.is_empty() {
        return;
    }
    let radii = Corners::default();
    for item in prepared {
        if item.draw.is_behind_text() != behind_text {
            continue;
        }
        let _ = window.paint_image(
            item.draw.clip_bounds.to_gpui_bounds(),
            item.draw.image_bounds.to_gpui_bounds(),
            radii,
            Arc::clone(&item.render_image),
            0,
            false,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::ZlibEncoder;
    use pawsh_core::{ImageSourceRect, InlineImageFormat, VisibleImageClip};
    use std::io::Write;

    #[test]
    fn rgba_to_render_image_produces_exact_straight_bgra8_pixels() {
        // 2x1 RGBA8: pixel 0 = (R=0x12, G=0x34, B=0x56, A=0x80), pixel 1 = (R=0xFF, G=0x00, B=0xAA, A=0x00)
        let rgba = [0x12, 0x34, 0x56, 0x80, 0xFF, 0x00, 0xAA, 0x00];
        let render_img = rgba_to_render_image(2, 1, &rgba).expect("build RenderImage");
        let sz = render_img.size(0);
        assert_eq!((sz.width.0, sz.height.0), (2, 1));
        assert_eq!(
            render_img.as_bytes(0),
            Some(&[0x56, 0x34, 0x12, 0x80, 0xAA, 0x00, 0xFF, 0x00][..])
        );
        assert_eq!(
            rgba_to_bgra(&rgba),
            vec![0x56, 0x34, 0x12, 0x80, 0xAA, 0x00, 0xFF, 0x00]
        );
        // Invalid dimensions rejected cleanly.
        assert!(rgba_to_render_image(0, 1, &[]).is_none());
        assert!(rgba_to_render_image(2, 2, &[0u8; 8]).is_none());
    }

    #[test]
    fn gpu_texture_cache_enforces_lru_budget_and_revision_invalidation() {
        // Budget = 32 bytes => holds at most two 2x2 RGBA8 textures (16 bytes each).
        let mut cache = InlineGraphicsTextureCache::new(8, 32);
        let img1 =
            InlineImageData::new(1, 1, InlineImageFormat::Rgba8, 2, 2, vec![1u8; 16]).unwrap();
        let img2 =
            InlineImageData::new(2, 1, InlineImageFormat::Rgba8, 2, 2, vec![2u8; 16]).unwrap();
        let img3 =
            InlineImageData::new(3, 1, InlineImageFormat::Rgba8, 2, 2, vec![3u8; 16]).unwrap();

        let r1 = cache.get_or_upload(&img1).unwrap();
        let r1_hit = cache.get_or_upload(&img1).unwrap();
        assert!(Arc::ptr_eq(&r1, &r1_hit));

        let _r2 = cache.get_or_upload(&img2).unwrap();
        assert_eq!(cache.used_bytes(), 32);
        assert_eq!(cache.len(), 2);

        // Touch img1 so img2 becomes LRU; uploading img3 must evict img2.
        let _ = cache.get_or_upload(&img1).unwrap();
        let _r3 = cache.get_or_upload(&img3).unwrap();
        assert_eq!(cache.used_bytes(), 32);
        assert_eq!(cache.len(), 2);
        let evicted = cache.drain_evicted();
        assert_eq!(evicted.len(), 1);

        // Bumping content_revision for img1 replaces its GPU texture and queues the old one for drop.
        let img1_v2 =
            InlineImageData::new(1, 2, InlineImageFormat::Rgba8, 2, 2, vec![9u8; 16]).unwrap();
        let r1_v2 = cache.get_or_upload(&img1_v2).unwrap();
        assert!(!Arc::ptr_eq(&r1, &r1_v2));
        assert_eq!(cache.drain_evicted().len(), 1);
    }

    #[test]
    fn cell_coordinate_layout_aspect_ratio_clipping_and_source_crop_math() {
        let img = Arc::new(
            InlineImageData::new(
                10,
                1,
                InlineImageFormat::Rgba8,
                100,
                50,
                vec![255u8; 100 * 50 * 4],
            )
            .unwrap(),
        );
        let viewport = ImageRectF32::new(8.0, 8.0, 800.0, 480.0); // 80x24 at 10x20 cell metrics

        // 1) Aspect-ratio fit: 100x50 image in 10x10 cell box (100x200 px) -> fits to 100x50 px at top-left.
        let p_fit = VisibleImagePlacement {
            placement_id: 1,
            image_id: 10,
            content_revision: 1,
            image: Arc::clone(&img),
            viewport_row: 2,
            col: 3,
            cols: 10,
            rows: 10,
            pixel_offset_x: 2,
            pixel_offset_y: 4,
            source_rect: ImageSourceRect::full(100, 50),
            clip: VisibleImageClip {
                clipped_top_rows: 0,
                clipped_bottom_rows: 0,
                visible_start_row: 2,
                visible_end_row: 12,
            },
            z_index: 0,
            preserve_aspect_ratio: true,
        };
        let draw_fit = compute_image_draw_geometry(&p_fit, 8.0, 8.0, viewport, 10.0, 20.0).unwrap();
        assert_eq!(
            draw_fit.clip_bounds,
            ImageRectF32::new(40.0, 52.0, 100.0, 50.0)
        );
        assert_eq!(draw_fit.image_bounds, draw_fit.clip_bounds);
        assert!(!draw_fit.is_behind_text());

        // 2) Top-clipped scrolled image (`viewport_row = -2`, `rows = 5`, stretch fill -> 100px tall, 40px clipped above top!).
        let p_clipped = VisibleImagePlacement {
            viewport_row: -2,
            col: 0,
            cols: 10,
            rows: 5,
            pixel_offset_x: 0,
            pixel_offset_y: 0,
            preserve_aspect_ratio: false,
            z_index: -3,
            ..p_fit.clone()
        };
        let draw_clip =
            compute_image_draw_geometry(&p_clipped, 8.0, 8.0, viewport, 10.0, 20.0).unwrap();
        assert!(draw_clip.is_behind_text());
        assert_eq!(
            draw_clip.image_bounds,
            ImageRectF32::new(8.0, -32.0, 100.0, 100.0)
        );
        assert_eq!(
            draw_clip.clip_bounds,
            ImageRectF32::new(8.0, 8.0, 100.0, 60.0)
        );

        // 3) Source crop projection (`x=25, y=10, w=50, h=25` onto 100x50 destination -> full texture projects to 200x100 shifted by (-50, -20)).
        let p_crop = VisibleImagePlacement {
            viewport_row: 1,
            col: 1,
            cols: 10,
            rows: 2,
            pixel_offset_x: 0,
            pixel_offset_y: 0,
            source_rect: ImageSourceRect {
                x: 25,
                y: 10,
                width: 50,
                height: 25,
            },
            preserve_aspect_ratio: false,
            ..p_fit
        };
        let draw_crop =
            compute_image_draw_geometry(&p_crop, 8.0, 8.0, viewport, 10.0, 20.0).unwrap();
        assert_eq!(
            draw_crop.clip_bounds,
            ImageRectF32::new(18.0, 28.0, 100.0, 40.0)
        );
        assert_eq!(
            draw_crop.image_bounds,
            ImageRectF32::new(-32.0, 12.0, 200.0, 80.0)
        );

        // 4) Completely offscreen image returns None.
        let p_off = VisibleImagePlacement {
            viewport_row: 30,
            ..p_clipped
        };
        assert!(compute_image_draw_geometry(&p_off, 8.0, 8.0, viewport, 10.0, 20.0).is_none());
    }

    #[test]
    fn pawsh_term_pure_rust_zlib_matches_flate2_across_all_compression_levels() {
        // Cross-check our zero-dependency RFC 1950/1951 inflate decoder in `pawsh-term` against
        // real `flate2::write::ZlibEncoder` outputs (stored, fixed Huffman, and dynamic Huffman).
        let mut payload = Vec::with_capacity(12_000);
        for i in 0..3_000u32 {
            payload.extend_from_slice(&[
                (i & 0xFF) as u8,
                ((i >> 3) & 0xFF) as u8,
                ((i * 17) & 0xFF) as u8,
                255,
            ]);
        }
        for level in [
            Compression::none(),
            Compression::fast(),
            Compression::default(),
            Compression::best(),
        ] {
            let mut enc = ZlibEncoder::new(Vec::new(), level);
            enc.write_all(&payload).unwrap();
            let compressed = enc.finish().unwrap();
            let decoded = pawsh_term::decompress_zlib_bounded(&compressed, payload.len())
                .expect("decompress flate2 zlib output");
            assert_eq!(decoded, payload);
        }

        // Also test highly repetitive input (exercises single-symbol dynamic Huffman distance trees).
        let repetitive = vec![0xABu8; 32_768];
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::best());
        enc.write_all(&repetitive).unwrap();
        let comp_rep = enc.finish().unwrap();
        assert_eq!(
            pawsh_term::decompress_zlib_bounded(&comp_rep, repetitive.len()).unwrap(),
            repetitive
        );
        // Verify bomb rejection on real flate2-compressed repetitive payload.
        assert_eq!(
            pawsh_term::decompress_zlib_bounded(&comp_rep, 1024),
            Err(pawsh_term::GraphicsError::DecompressionLimitExceeded)
        );
    }
}
