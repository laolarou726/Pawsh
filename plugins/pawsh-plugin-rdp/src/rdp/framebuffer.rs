//! High-performance zero-swizzle BGRA8 framebuffer bridge and dirty-rect coalescer
//! between `ironrdp_session::image::DecodedImage` (`PixelFormat::BgrA32`) and Pawsh's
//! double-buffered tiled [`DesktopBackBuffer`] / [`DesktopFramebuffer`].

use ironrdp_graphics::image_processing::PixelFormat;
use ironrdp_graphics::pointer::DecodedPointer;
use ironrdp_pdu::geometry::InclusiveRectangle;
use ironrdp_session::image::DecodedImage;
use pawsh_core::{
    DesktopBackBuffer, DesktopCursorShape, DesktopRect, MAX_DESKTOP_CURSOR_DIM, rgba_to_bgra_slice,
};
use std::sync::Arc;

/// Maximum number of disjoint dirty rectangles retained before coalescing into a single union box.
pub const MAX_DISJOINT_DIRTY_RECTS: usize = 16;

/// Creates a new `DecodedImage` directly in GPUI's native straight-alpha BGRA8 pixel format
/// so RDP codecs write BGRA8 pixels directly with zero per-frame RGBA→BGRA swizzle pass.
pub fn new_bgra_decoded_image(width: u16, height: u16) -> DecodedImage {
    DecodedImage::new(PixelFormat::BgrA32, width, height)
}

/// Reusable zero-allocation dirty-rectangle accumulator and coalescer.
#[derive(Debug, Default)]
pub struct DirtyRegionAccumulator {
    rects: Vec<DesktopRect>,
    full_dirty: bool,
}

impl DirtyRegionAccumulator {
    pub fn with_capacity(cap: usize) -> Self {
        Self {
            rects: Vec::with_capacity(cap),
            full_dirty: false,
        }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        !self.full_dirty && self.rects.is_empty()
    }

    #[inline]
    pub fn len(&self) -> usize {
        if self.full_dirty { 1 } else { self.rects.len() }
    }

    #[inline]
    pub fn rects(&self) -> &[DesktopRect] {
        &self.rects
    }

    #[inline]
    pub fn is_full_dirty(&self) -> bool {
        self.full_dirty
    }

    #[inline]
    pub fn clear(&mut self) {
        self.rects.clear();
        self.full_dirty = false;
    }

    #[inline]
    pub fn mark_full(&mut self) {
        self.rects.clear();
        self.full_dirty = true;
    }

    /// Clamps an RDP [`InclusiveRectangle`] to `(fb_width, fb_height)` and merges it into the
    /// accumulated dirty set with zero heap allocations once capacity is warmed.
    pub fn push_inclusive(&mut self, rect: &InclusiveRectangle, fb_width: u32, fb_height: u32) {
        if self.full_dirty || fb_width == 0 || fb_height == 0 {
            return;
        }
        let Some(clamped) = clamp_inclusive_rect(rect, fb_width, fb_height) else {
            return;
        };
        self.push_rect(clamped, fb_width, fb_height);
    }

    /// Pushes an already-clamped [`DesktopRect`], merging overlapping or adjacent rectangles
    /// and collapsing to the bounding union if the count exceeds [`MAX_DISJOINT_DIRTY_RECTS`].
    pub fn push_rect(&mut self, mut rect: DesktopRect, fb_width: u32, fb_height: u32) {
        if self.full_dirty || rect.width == 0 || rect.height == 0 {
            return;
        }
        if rect.x == 0 && rect.y == 0 && rect.width >= fb_width && rect.height >= fb_height {
            self.mark_full();
            return;
        }

        // Merge with any overlapping or edge-adjacent existing rectangle in place.
        let mut idx = 0;
        while idx < self.rects.len() {
            if rects_overlap_or_touch(self.rects[idx], rect) {
                rect = rect_union(self.rects[idx], rect);
                self.rects.swap_remove(idx);
                // Restart merge check in case the expanded union now touches earlier rects.
                idx = 0;
            } else {
                idx += 1;
            }
        }

        if self.rects.len() >= MAX_DISJOINT_DIRTY_RECTS {
            let mut union = rect;
            for existing in self.rects.drain(..) {
                union = rect_union(union, existing);
            }
            self.rects.push(union);
        } else {
            self.rects.push(rect);
        }
    }
}

/// Transfers accumulated dirty regions from IronRDP's BGRA8 [`DecodedImage`] into Pawsh's
/// worker-exclusive [`DesktopBackBuffer`], returning the number of blitted rectangles.
///
/// Steady-state cost: zero heap allocations, copies only dirty scanlines directly (BGRA8 -> BGRA8).
pub fn sync_decoded_image_to_backbuffer(
    image: &DecodedImage,
    back: &mut DesktopBackBuffer,
    dirty: &mut DirtyRegionAccumulator,
) -> u32 {
    let img_w = u32::from(image.width());
    let img_h = u32::from(image.height());
    if img_w == 0 || img_h == 0 {
        dirty.clear();
        return 0;
    }

    let resized = back.dimensions() != (img_w, img_h);
    if resized {
        if !back.resize(img_w, img_h) {
            dirty.clear();
            return 0;
        }
        dirty.mark_full();
    }

    if dirty.is_empty() {
        return 0;
    }

    let src_data = image.data();
    let src_stride = image.stride();
    let expected_bytes = (img_h as usize).saturating_mul(src_stride);
    if src_data.len() < expected_bytes {
        dirty.clear();
        return 0;
    }

    if dirty.is_full_dirty() {
        let full = DesktopRect {
            x: 0,
            y: 0,
            width: img_w,
            height: img_h,
        };
        back.blit_bgra_rect(full, src_data, src_stride);
        dirty.clear();
        return 1;
    }

    let mut blitted = 0u32;
    for &rect in dirty.rects() {
        let offset = (rect.y as usize)
            .saturating_mul(src_stride)
            .saturating_add((rect.x as usize).saturating_mul(4));
        if offset < src_data.len() {
            back.blit_bgra_rect(rect, &src_data[offset..], src_stride);
            blitted = blitted.saturating_add(1);
        }
    }
    dirty.clear();
    blitted
}

/// Converts an IronRDP [`DecodedPointer`] (straight RGBA8) into a Pawsh [`DesktopCursorShape`]
/// (straight BGRA8), invoked only when the remote cursor sprite changes (never per frame).
pub fn convert_rdp_pointer_to_cursor(pointer: &DecodedPointer) -> Option<Arc<DesktopCursorShape>> {
    let w = u32::from(pointer.width);
    let h = u32::from(pointer.height);
    if w == 0 || h == 0 || w > MAX_DESKTOP_CURSOR_DIM || h > MAX_DESKTOP_CURSOR_DIM {
        return None;
    }
    let expected_bytes = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    if pointer.bitmap_data.len() < expected_bytes {
        return None;
    }
    let mut bgra = vec![0u8; expected_bytes];
    rgba_to_bgra_slice(&pointer.bitmap_data[..expected_bytes], &mut bgra);

    Some(Arc::new(DesktopCursorShape {
        width: w,
        height: h,
        hotspot_x: u32::from(pointer.hotspot_x).min(w.saturating_sub(1)),
        hotspot_y: u32::from(pointer.hotspot_y).min(h.saturating_sub(1)),
        bgra: Arc::from(bgra),
    }))
}

/// Converts an inclusive RDP rectangle `[left..=right, top..=bottom]` into a clamped
/// half-open [`DesktopRect`], returning `None` if empty or completely outside `(fb_width, fb_height)`.
#[inline]
pub fn clamp_inclusive_rect(
    rect: &InclusiveRectangle,
    fb_width: u32,
    fb_height: u32,
) -> Option<DesktopRect> {
    if fb_width == 0 || fb_height == 0 || rect.left > rect.right || rect.top > rect.bottom {
        return None;
    }
    let left = u32::from(rect.left);
    let top = u32::from(rect.top);
    if left >= fb_width || top >= fb_height {
        return None;
    }
    let right_excl = u32::from(rect.right).saturating_add(1).min(fb_width);
    let bottom_excl = u32::from(rect.bottom).saturating_add(1).min(fb_height);
    let width = right_excl.saturating_sub(left);
    let height = bottom_excl.saturating_sub(top);
    if width == 0 || height == 0 {
        return None;
    }
    Some(DesktopRect {
        x: left,
        y: top,
        width,
        height,
    })
}

#[inline]
const fn rects_overlap_or_touch(a: DesktopRect, b: DesktopRect) -> bool {
    let a_r = a.x.saturating_add(a.width);
    let a_b = a.y.saturating_add(a.height);
    let b_r = b.x.saturating_add(b.width);
    let b_b = b.y.saturating_add(b.height);
    a.x <= b_r && b.x <= a_r && a.y <= b_b && b.y <= a_b
}

#[inline]
const fn rect_union(a: DesktopRect, b: DesktopRect) -> DesktopRect {
    let x = if a.x < b.x { a.x } else { b.x };
    let y = if a.y < b.y { a.y } else { b.y };
    let a_r = a.x.saturating_add(a.width);
    let b_r = b.x.saturating_add(b.width);
    let r = if a_r > b_r { a_r } else { b_r };
    let a_b = a.y.saturating_add(a.height);
    let b_b = b.y.saturating_add(b.height);
    let bot = if a_b > b_b { a_b } else { b_b };
    DesktopRect {
        x,
        y,
        width: r.saturating_sub(x),
        height: bot.saturating_sub(y),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coalesces_adjacent_and_caps_disjoint_dirty_rects() {
        let mut acc = DirtyRegionAccumulator::with_capacity(MAX_DISJOINT_DIRTY_RECTS);
        acc.push_inclusive(
            &InclusiveRectangle {
                left: 0,
                top: 0,
                right: 9,
                bottom: 9,
            },
            1920,
            1080,
        );
        acc.push_inclusive(
            &InclusiveRectangle {
                left: 10,
                top: 0,
                right: 19,
                bottom: 9,
            },
            1920,
            1080,
        );
        assert_eq!(acc.rects().len(), 1);
        assert_eq!(
            acc.rects()[0],
            DesktopRect {
                x: 0,
                y: 0,
                width: 20,
                height: 10
            }
        );

        // Out-of-bounds rectangle is safely rejected.
        acc.push_inclusive(
            &InclusiveRectangle {
                left: 2000,
                top: 2000,
                right: 2100,
                bottom: 2100,
            },
            1920,
            1080,
        );
        assert_eq!(acc.rects().len(), 1);

        // Pushing > MAX_DISJOINT_DIRTY_RECTS collapses cleanly into bounding union.
        acc.clear();
        for i in 0..30u16 {
            let x = i * 40;
            acc.push_inclusive(
                &InclusiveRectangle {
                    left: x,
                    top: 0,
                    right: x + 10,
                    bottom: 10,
                },
                1920,
                1080,
            );
        }
        assert!(acc.rects().len() <= MAX_DISJOINT_DIRTY_RECTS);
    }

    #[test]
    fn converts_pointer_rgba_to_bgra_preserving_alpha() {
        let ptr = DecodedPointer {
            width: 2,
            height: 1,
            hotspot_x: 1,
            hotspot_y: 0,
            bitmap_data: vec![
                0x11, 0x22, 0x33, 0x80, // pixel 0: R=11 G=22 B=33 A=80
                0xAA, 0xBB, 0xCC, 0x00, // pixel 1: transparent
            ],
        };
        let shape = convert_rdp_pointer_to_cursor(&ptr).expect("valid cursor");
        assert_eq!(shape.width, 2);
        assert_eq!(shape.height, 1);
        assert_eq!(shape.hotspot_x, 1);
        assert_eq!(
            shape.bgra.as_ref(),
            &[0x33, 0x22, 0x11, 0x80, 0xCC, 0xBB, 0xAA, 0x00]
        );
    }
}
