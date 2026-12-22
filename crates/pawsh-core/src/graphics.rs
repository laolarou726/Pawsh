//! Pure-data inline terminal graphics domain types (Kitty Graphics, Sixel, iTerm2).
//!
//! Zero UI or decoding dependencies — Layer 0 shared contract between `pawsh-term`
//! protocol parsers / bounded LRU storage and `pawsh-app` GPU texture compositing.

use serde::{Deserialize, Serialize};
use std::sync::{Arc, OnceLock};

/// Maximum permitted image width or height in pixels (`4096×4096` hard safety cap).
pub const MAX_INLINE_IMAGE_DIMENSION: u32 = 4_096;

/// Maximum permitted decoded RGBA8 buffer size for a single image (`16 MiB`).
pub const MAX_INLINE_IMAGE_BYTES: usize = 16 * 1024 * 1024;

/// Default per-session bounded LRU memory budget for stored inline images (`64 MiB`).
pub const DEFAULT_GRAPHICS_MEMORY_BUDGET: usize = 64 * 1024 * 1024;

/// Maximum retained inline image placements per terminal session (prevents placement-flood DoS).
pub const MAX_INLINE_PLACEMENTS: usize = 1_024;

/// Maximum raw wire/compressed payload bytes buffered for a single graphics transmission (`16 MiB`).
pub const MAX_GRAPHICS_PAYLOAD_BYTES: usize = 16 * 1024 * 1024;

/// Source wire format / protocol of an inline terminal image.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InlineImageFormat {
    /// Raw 32-bit RGBA8 pixels (e.g. Kitty `f=32`).
    Rgba8,
    /// Raw 24-bit RGB8 pixels converted to opaque RGBA8 (e.g. Kitty `f=24`).
    Rgb8,
    /// Decoded PNG image (e.g. Kitty `f=100` or iTerm2 PNG).
    Png,
    /// Decoded DEC Sixel raster (`DCS q`).
    Sixel,
    /// Decoded iTerm2 inline image (`OSC 1337;File=...`).
    ITerm2,
}

/// Validates image pixel dimensions against strict security/memory caps and returns
/// the required RGBA8 byte length (`width_px * height_px * 4`) when valid.
#[inline]
pub const fn validate_image_dimensions(width_px: u32, height_px: u32) -> Option<usize> {
    if width_px == 0
        || height_px == 0
        || width_px > MAX_INLINE_IMAGE_DIMENSION
        || height_px > MAX_INLINE_IMAGE_DIMENSION
    {
        return None;
    }
    let Some(pixels) = (width_px as usize).checked_mul(height_px as usize) else {
        return None;
    };
    let Some(bytes) = pixels.checked_mul(4) else {
        return None;
    };
    if bytes > MAX_INLINE_IMAGE_BYTES {
        return None;
    }
    Some(bytes)
}

/// Immutable decoded straight-alpha RGBA8 inline image stored inside a terminal session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineImageData {
    /// Session-scoped image identifier (`>= 1`).
    pub id: u32,
    /// Monotonic revision bumped whenever pixel contents for `id` are created or replaced.
    pub content_revision: u64,
    /// Original protocol/pixel format from which `rgba` was decoded.
    pub format: InlineImageFormat,
    /// Intrinsic image width in pixels (`1..=MAX_INLINE_IMAGE_DIMENSION`).
    pub width_px: u32,
    /// Intrinsic image height in pixels (`1..=MAX_INLINE_IMAGE_DIMENSION`).
    pub height_px: u32,
    /// Packed straight-alpha RGBA8 pixels (`len == width_px * height_px * 4`).
    pub rgba: Arc<[u8]>,
}

impl InlineImageData {
    /// Constructs a validated [`InlineImageData`], returning `None` if dimensions exceed
    /// [`MAX_INLINE_IMAGE_DIMENSION`], decoded size exceeds [`MAX_INLINE_IMAGE_BYTES`], or
    /// `rgba.len() != width_px * height_px * 4`.
    pub fn new(
        id: u32,
        content_revision: u64,
        format: InlineImageFormat,
        width_px: u32,
        height_px: u32,
        rgba: impl Into<Arc<[u8]>>,
    ) -> Option<Self> {
        let expected = validate_image_dimensions(width_px, height_px)?;
        let rgba: Arc<[u8]> = rgba.into();
        if rgba.len() != expected {
            return None;
        }
        Some(Self {
            id,
            content_revision,
            format,
            width_px,
            height_px,
            rgba,
        })
    }

    /// Returns the decoded RGBA8 payload size in bytes.
    #[inline]
    pub fn byte_len(&self) -> usize {
        self.rgba.len()
    }

    /// Returns the `(image_id, content_revision)` texture cache key.
    #[inline]
    pub const fn cache_key(&self) -> (u32, u64) {
        (self.id, self.content_revision)
    }
}

/// Source pixel crop rectangle within an [`InlineImageData`].
///
/// A `width` or `height` of `0` means "extend to the right/bottom edge of the image".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ImageSourceRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl ImageSourceRect {
    /// Creates an uncropped source rectangle covering the full `width_px × height_px` image.
    #[inline]
    pub const fn full(width_px: u32, height_px: u32) -> Self {
        Self {
            x: 0,
            y: 0,
            width: width_px,
            height: height_px,
        }
    }

    /// Resolves and clamps this source crop rectangle against an image of `img_w × img_h`.
    /// Returns `None` if the clamped crop has zero area or lies completely outside the image.
    #[inline]
    pub const fn clamp_to_image(self, img_w: u32, img_h: u32) -> Option<Self> {
        if img_w == 0 || img_h == 0 || self.x >= img_w || self.y >= img_h {
            return None;
        }
        let max_w = img_w - self.x;
        let max_h = img_h - self.y;
        let w = if self.width == 0 || self.width > max_w {
            max_w
        } else {
            self.width
        };
        let h = if self.height == 0 || self.height > max_h {
            max_h
        } else {
            self.height
        };
        if w == 0 || h == 0 {
            return None;
        }
        Some(Self {
            x: self.x,
            y: self.y,
            width: w,
            height: h,
        })
    }
}

/// Scrollback-anchored placement of an inline image onto the terminal character grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ImagePlacement {
    /// Placement identifier (`>= 1`, unique per `(image_id, placement_id)` or auto-assigned).
    pub placement_id: u32,
    /// Referenced [`InlineImageData::id`].
    pub image_id: u32,
    /// Monotonic scrollback-anchored absolute line index (`AbsLineTracker` space) of top row.
    pub abs_row: i64,
    /// Leftmost 0-indexed terminal column.
    pub col: usize,
    /// Horizontal cell span (`>= 1`).
    pub cols: usize,
    /// Vertical cell span (`>= 1`).
    pub rows: usize,
    /// Sub-cell horizontal pixel offset (Kitty `X`).
    pub pixel_offset_x: u32,
    /// Sub-cell vertical pixel offset (Kitty `Y`).
    pub pixel_offset_y: u32,
    /// Optional source pixel crop rectangle (`0` width/height = full remaining extent).
    pub source_rect: ImageSourceRect,
    /// Layer order: `< 0` composites behind terminal text glyphs, `>= 0` composites above cells.
    pub z_index: i32,
    /// Whether to preserve intrinsic aspect ratio within `(cols * cell_w, rows * cell_h)`.
    pub preserve_aspect_ratio: bool,
}

impl ImagePlacement {
    /// Returns the exclusive bottom absolute line coordinate (`abs_row + rows`).
    #[inline]
    pub const fn abs_bottom_excl(&self) -> i64 {
        let rows_u64 = self.rows as u64;
        let rows_i64 = if rows_u64 > i64::MAX.cast_unsigned() {
            i64::MAX
        } else {
            rows_u64.cast_signed()
        };
        self.abs_row.saturating_add(rows_i64)
    }

    /// Returns `true` if this placement covers the cell at `(abs_line, col)`.
    #[inline]
    pub const fn contains_cell(&self, abs_line: i64, col: usize) -> bool {
        abs_line >= self.abs_row
            && abs_line < self.abs_bottom_excl()
            && col >= self.col
            && col < self.col.saturating_add(self.cols)
    }
}

/// Viewport vertical clipping metadata for a visible inline image placement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VisibleImageClip {
    /// Number of placement rows clipped off above viewport row `0`.
    pub clipped_top_rows: usize,
    /// Number of placement rows clipped off below viewport row `viewport_rows - 1`.
    pub clipped_bottom_rows: usize,
    /// First visible viewport row index (`0..viewport_rows`).
    pub visible_start_row: usize,
    /// Exclusive last visible viewport row index (`visible_start_row..=viewport_rows`).
    pub visible_end_row: usize,
}

/// Viewport-projected inline image placement ready for lock-free GPU compositing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VisibleImagePlacement {
    pub placement_id: u32,
    pub image_id: u32,
    pub content_revision: u64,
    /// Shared reference to the immutable decoded RGBA8 image pixels (cheap `Arc::clone`).
    pub image: Arc<InlineImageData>,
    /// Unclipped top row relative to viewport row `0` (may be negative when partially scrolled off top).
    pub viewport_row: i32,
    /// Leftmost 0-indexed viewport column.
    pub col: usize,
    /// Full horizontal cell span (`>= 1`).
    pub cols: usize,
    /// Full vertical cell span (`>= 1`).
    pub rows: usize,
    /// Sub-cell horizontal pixel offset.
    pub pixel_offset_x: u32,
    /// Sub-cell vertical pixel offset.
    pub pixel_offset_y: u32,
    /// Clamped non-empty source pixel crop rectangle inside `image`.
    pub source_rect: ImageSourceRect,
    /// Viewport row clipping bounds for partially scrolled images.
    pub clip: VisibleImageClip,
    /// Layer order (`< 0` behind text, `>= 0` above cells).
    pub z_index: i32,
    /// Whether to preserve intrinsic aspect ratio inside the placement cell rectangle.
    pub preserve_aspect_ratio: bool,
}

impl VisibleImagePlacement {
    /// Returns `true` when this placement composites behind terminal text glyphs (`z_index < 0`).
    #[inline]
    pub const fn is_behind_text(&self) -> bool {
        self.z_index < 0
    }
}

/// Returns a shared static empty `Arc<[VisibleImagePlacement]>` (0 allocations when unused).
#[inline]
pub fn empty_visible_images() -> Arc<[VisibleImagePlacement]> {
    static EMPTY: OnceLock<Arc<[VisibleImagePlacement]>> = OnceLock::new();
    Arc::clone(EMPTY.get_or_init(|| Arc::from(Vec::<VisibleImagePlacement>::new())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_dimensions_enforces_safety_caps() {
        assert_eq!(validate_image_dimensions(0, 10), None);
        assert_eq!(validate_image_dimensions(10, 0), None);
        assert_eq!(
            validate_image_dimensions(MAX_INLINE_IMAGE_DIMENSION + 1, 1),
            None
        );
        // 4096 * 4096 * 4 = 64 MiB > 16 MiB single-image cap => rejected!
        assert_eq!(
            validate_image_dimensions(MAX_INLINE_IMAGE_DIMENSION, MAX_INLINE_IMAGE_DIMENSION),
            None
        );
        // 2048 * 2048 * 4 = 16 MiB == MAX_INLINE_IMAGE_BYTES => accepted!
        assert_eq!(
            validate_image_dimensions(2048, 2048),
            Some(MAX_INLINE_IMAGE_BYTES)
        );
        assert_eq!(validate_image_dimensions(4, 3), Some(48));
    }

    #[test]
    fn inline_image_data_validates_payload_length_and_source_crop() {
        let ok = InlineImageData::new(7, 1, InlineImageFormat::Rgba8, 2, 2, vec![255u8; 16])
            .expect("valid 2x2 RGBA8");
        assert_eq!(ok.byte_len(), 16);
        assert_eq!(ok.cache_key(), (7, 1));

        // Wrong byte length rejected.
        assert!(
            InlineImageData::new(7, 1, InlineImageFormat::Rgba8, 2, 2, vec![0u8; 12]).is_none()
        );

        // Source crop clamping.
        assert_eq!(
            ImageSourceRect::default().clamp_to_image(100, 50),
            Some(ImageSourceRect::full(100, 50))
        );
        assert_eq!(
            ImageSourceRect {
                x: 80,
                y: 40,
                width: 50,
                height: 50,
            }
            .clamp_to_image(100, 50),
            Some(ImageSourceRect {
                x: 80,
                y: 40,
                width: 20,
                height: 10,
            })
        );
        assert_eq!(
            ImageSourceRect {
                x: 100,
                y: 0,
                width: 10,
                height: 10,
            }
            .clamp_to_image(100, 50),
            None
        );
    }

    #[test]
    fn empty_visible_images_shares_static_allocation() {
        let a = empty_visible_images();
        let b = empty_visible_images();
        assert!(a.is_empty());
        assert!(Arc::ptr_eq(&a, &b));
    }
}
