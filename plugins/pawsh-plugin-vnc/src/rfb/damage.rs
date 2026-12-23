//! Zero-allocation dirty-rectangle damage coalescer for RFB framebuffer updates.
//!
//! Merges overlapping and adjacent rectangles in-place on a pre-allocated buffer (zero heap
//! allocations in steady state) and collapses to the union bounding box when fragment count
//! exceeds `MAX_COALESCED_RECTS` or damaged area exceeds 60% of the framebuffer.

use pawsh_core::DesktopRect;

/// Maximum retained distinct damage rectangles before collapsing to a union bounding box.
pub const MAX_COALESCED_RECTS: usize = 64;

/// Reusable dirty-rectangle accumulator with zero steady-state allocations.
#[derive(Clone, Debug)]
pub struct DamageCoalescer {
    rects: Vec<DesktopRect>,
    fb_width: u32,
    fb_height: u32,
    total_area: u64,
    collapsed: bool,
}

impl Default for DamageCoalescer {
    fn default() -> Self {
        Self::new(0, 0)
    }
}

impl DamageCoalescer {
    pub fn new(fb_width: u32, fb_height: u32) -> Self {
        Self {
            rects: Vec::with_capacity(MAX_COALESCED_RECTS),
            fb_width,
            fb_height,
            total_area: 0,
            collapsed: false,
        }
    }

    /// Updates framebuffer dimensions and clears accumulated damage.
    pub fn reset_for_size(&mut self, fb_width: u32, fb_height: u32) {
        self.fb_width = fb_width;
        self.fb_height = fb_height;
        self.clear();
    }

    /// Clears damage without releasing underlying buffer capacity.
    #[inline]
    pub fn clear(&mut self) {
        self.rects.clear();
        self.total_area = 0;
        self.collapsed = false;
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.rects.is_empty()
    }

    #[inline]
    pub fn rects(&self) -> &[DesktopRect] {
        &self.rects
    }

    /// Marks the entire framebuffer dirty.
    pub fn mark_full(&mut self) {
        self.rects.clear();
        if self.fb_width == 0 || self.fb_height == 0 {
            self.total_area = 0;
            self.collapsed = false;
            return;
        }
        self.rects.push(DesktopRect {
            x: 0,
            y: 0,
            width: self.fb_width,
            height: self.fb_height,
        });
        self.total_area = u64::from(self.fb_width) * u64::from(self.fb_height);
        self.collapsed = true;
    }

    /// Adds a dirty rectangle, clamping to framebuffer bounds and coalescing overlapping or
    /// edge-adjacent rectangles in-place.
    pub fn push(&mut self, rect: DesktopRect) {
        let Some(clamped) = clamp_rect(rect, self.fb_width, self.fb_height) else {
            return;
        };

        if self.collapsed {
            if let Some(first) = self.rects.first_mut() {
                *first = union_rect(*first, clamped);
                self.total_area = rect_area(*first);
            } else {
                self.rects.push(clamped);
                self.total_area = rect_area(clamped);
            }
            return;
        }

        // Fast-path merge against existing overlapping or edge-adjacent rectangles.
        let mut candidate = clamped;
        let mut idx = 0;
        while idx < self.rects.len() {
            let existing = self.rects[idx];
            if contains_rect(existing, candidate) {
                return;
            }
            if intersects_or_touches(existing, candidate) {
                candidate = union_rect(existing, candidate);
                self.total_area = self.total_area.saturating_sub(rect_area(existing));
                self.rects.swap_remove(idx);
                // Restart scan from 0 because expanded candidate may now overlap earlier rects.
                idx = 0;
                continue;
            }
            idx += 1;
        }

        if self.rects.len() >= MAX_COALESCED_RECTS {
            self.collapse_with(candidate);
            return;
        }

        self.total_area = self.total_area.saturating_add(rect_area(candidate));
        self.rects.push(candidate);

        let fb_area = u64::from(self.fb_width) * u64::from(self.fb_height);
        if fb_area > 0 && self.total_area.saturating_mul(10) > fb_area.saturating_mul(6) {
            self.collapse_existing();
        }
    }

    fn collapse_with(&mut self, extra: DesktopRect) {
        let mut acc = extra;
        for &r in &self.rects {
            acc = union_rect(acc, r);
        }
        self.rects.clear();
        self.rects.push(acc);
        self.total_area = rect_area(acc);
        self.collapsed = true;
    }

    fn collapse_existing(&mut self) {
        let Some(&first) = self.rects.first() else {
            return;
        };
        let mut acc = first;
        for &r in &self.rects[1..] {
            acc = union_rect(acc, r);
        }
        self.rects.clear();
        self.rects.push(acc);
        self.total_area = rect_area(acc);
        self.collapsed = true;
    }
}

#[inline]
const fn rect_area(r: DesktopRect) -> u64 {
    (r.width as u64) * (r.height as u64)
}

#[inline]
fn clamp_rect(r: DesktopRect, fb_w: u32, fb_h: u32) -> Option<DesktopRect> {
    if r.width == 0 || r.height == 0 || r.x >= fb_w || r.y >= fb_h {
        return None;
    }
    let w = r.width.min(fb_w - r.x);
    let h = r.height.min(fb_h - r.y);
    if w == 0 || h == 0 {
        return None;
    }
    Some(DesktopRect {
        x: r.x,
        y: r.y,
        width: w,
        height: h,
    })
}

#[inline]
const fn contains_rect(outer: DesktopRect, inner: DesktopRect) -> bool {
    let ox2 = outer.x.saturating_add(outer.width);
    let oy2 = outer.y.saturating_add(outer.height);
    let ix2 = inner.x.saturating_add(inner.width);
    let iy2 = inner.y.saturating_add(inner.height);
    outer.x <= inner.x && outer.y <= inner.y && ox2 >= ix2 && oy2 >= iy2
}

#[inline]
const fn intersects_or_touches(a: DesktopRect, b: DesktopRect) -> bool {
    let ax2 = a.x.saturating_add(a.width);
    let ay2 = a.y.saturating_add(a.height);
    let bx2 = b.x.saturating_add(b.width);
    let by2 = b.y.saturating_add(b.height);

    // Overlap or share a full edge (only merge touching rects if they overlap on the other axis
    // or match span so diagonal corners don't blow up bounding boxes unnecessarily).
    let x_overlap = a.x < bx2 && b.x < ax2;
    let y_overlap = a.y < by2 && b.y < ay2;
    if x_overlap && y_overlap {
        return true;
    }
    let touch_x = (ax2 == b.x || bx2 == a.x) && a.y == b.y && a.height == b.height;
    let touch_y = (ay2 == b.y || by2 == a.y) && a.x == b.x && a.width == b.width;
    touch_x || touch_y
}

#[inline]
fn union_rect(a: DesktopRect, b: DesktopRect) -> DesktopRect {
    let x1 = a.x.min(b.x);
    let y1 = a.y.min(b.y);
    let x2 = a.x.saturating_add(a.width).max(b.x.saturating_add(b.width));
    let y2 =
        a.y.saturating_add(a.height)
            .max(b.y.saturating_add(b.height));
    DesktopRect {
        x: x1,
        y: y1,
        width: x2.saturating_sub(x1),
        height: y2.saturating_sub(y1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coalesces_overlapping_and_adjacent_rects_with_exact_bounds() {
        let mut dmg = DamageCoalescer::new(1920, 1080);
        // Two horizontally adjacent tiles of identical height merge cleanly.
        dmg.push(DesktopRect {
            x: 0,
            y: 0,
            width: 64,
            height: 64,
        });
        dmg.push(DesktopRect {
            x: 64,
            y: 0,
            width: 64,
            height: 64,
        });
        assert_eq!(dmg.rects().len(), 1);
        assert_eq!(
            dmg.rects()[0],
            DesktopRect {
                x: 0,
                y: 0,
                width: 128,
                height: 64,
            }
        );

        // Disjoint rect stays separate.
        dmg.push(DesktopRect {
            x: 500,
            y: 500,
            width: 32,
            height: 32,
        });
        assert_eq!(dmg.rects().len(), 2);

        // Contained rect is a no-op.
        dmg.push(DesktopRect {
            x: 10,
            y: 10,
            width: 10,
            height: 10,
        });
        assert_eq!(dmg.rects().len(), 2);
    }

    #[test]
    fn collapses_to_union_when_exceeding_max_rects_or_area_threshold() {
        let mut dmg = DamageCoalescer::new(1920, 1080);
        for i in 0..80u32 {
            dmg.push(DesktopRect {
                x: (i % 10) * 180,
                y: (i / 10) * 120,
                width: 16,
                height: 16,
            });
        }
        assert_eq!(dmg.rects().len(), 1);
        assert_eq!(dmg.rects()[0].x, 0);
        assert_eq!(dmg.rects()[0].y, 0);
    }
}
