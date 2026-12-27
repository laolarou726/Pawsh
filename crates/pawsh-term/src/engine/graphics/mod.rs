//! Inline terminal graphics protocols (Kitty Graphics `APC G`, DEC Sixel `DCS q`,
//! iTerm2 `OSC 1337;File=...`), pure-Rust RFC 1950/1951 zlib/DEFLATE + PNG + BMP decoders,
//! sandboxed Kitty transmission media (`t=f`, `t=t`, `t=s`), Unicode placeholders (`U=1`),
//! basic animation frames (`a=f`, `a=a`, `a=c`), and bounded LRU session image store.
//!
//! Every decoder enforces hard dimension (`MAX_INLINE_IMAGE_DIMENSION`), single-image
//! (`MAX_INLINE_IMAGE_BYTES`), compressed-wire (`MAX_GRAPHICS_PAYLOAD_BYTES`), and
//! session-budget caps to prevent decompression bombs and memory exhaustion.

pub mod animation;
mod codec;
mod image_decode;
mod iterm2;
mod kitty;
pub mod media;
pub mod placeholders;
mod sixel;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use pawsh_core::{
    DEFAULT_GRAPHICS_MEMORY_BUDGET, ImagePlacement, ImageSourceRect, InlineImageData,
    InlineImageFormat, MAX_GRAPHICS_PAYLOAD_BYTES, MAX_INLINE_IMAGE_BYTES, MAX_INLINE_PLACEMENTS,
    VisibleImageClip, VisibleImagePlacement, empty_visible_images,
};
use rustc_hash::FxHashMap;

pub use animation::{AnimationPlaybackState, DEFAULT_FRAME_GAP_MS, MAX_ANIMATION_FRAMES_PER_IMAGE};
pub use codec::{decode_base64_bounded, decompress_zlib_bounded};
pub use image_decode::{decode_bmp, decode_png};
pub use iterm2::{ITerm2Dimension, ITerm2FileArgs, parse_iterm2_file_payload};
pub use media::{KITTY_TEMP_PATH_MARKER, load_kitty_medium_payload};
pub use placeholders::{
    KITTY_DIACRITICS, ParsedPlaceholderCell, PlaceholderCellInput, UNICODE_PLACEHOLDER_CHAR,
    VirtualPlacement, diacritic_to_index, index_to_diacritic, parse_placeholder_cell,
};
pub use sixel::{DecodedSixel, decode_sixel};

#[cfg(test)]
pub(crate) use codec::adler32;
pub(crate) use image_decode::PNG_SIGNATURE;
#[cfg(test)]
pub(crate) use image_decode::{crc32_ieee, paeth_predictor};
pub(crate) use placeholders::ansi_color_to_kitty_id;

use animation::ImageAnimation;
use kitty::PendingKittyTransfer;

/// Fallback cell width in pixels when the UI has not yet reported font metrics.
const DEFAULT_CELL_WIDTH_PX: u32 = 8;
/// Fallback cell height in pixels when the UI has not yet reported font metrics.
const DEFAULT_CELL_HEIGHT_PX: u32 = 16;
/// Maximum PNG chunk count permitted in a single image.
pub(super) const MAX_PNG_CHUNKS: usize = 4_096;
/// Maximum Sixel color registers (VT340 supports 256).
pub(super) const SIXEL_PALETTE_LEN: usize = 256;

#[inline]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "channel value is rounded and clamped to 0.0..=255.0 before narrowing to u8"
)]
pub(super) fn f32_to_u8_clamped(v: f32) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

#[inline]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "dimension is clamped to >= 0.0 and ceiled into a cell count"
)]
pub(super) fn f32_ceil_to_usize(v: f32) -> usize {
    v.max(0.0).ceil() as usize
}

#[inline]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "pixel ratio is clamped to >= 0.0 and ceiled into a cell span"
)]
pub(super) fn f64_ceil_to_usize(v: f64) -> usize {
    v.max(0.0).ceil() as usize
}

#[inline]
pub(super) fn u64_to_i64_sat(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

#[inline]
pub(super) fn usize_to_i64_sat(v: usize) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

#[inline]
pub(super) fn i64_to_usize_sat(v: i64) -> usize {
    if v <= 0 {
        0
    } else {
        usize::try_from(v).unwrap_or(usize::MAX)
    }
}

/// Error returned by pure-Rust inline graphics decoders and protocol parsers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GraphicsError {
    InvalidBase64,
    PayloadTooLarge,
    InvalidZlib(&'static str),
    DecompressionLimitExceeded,
    InvalidPng(&'static str),
    InvalidBmp(&'static str),
    InvalidDimensions,
    UnsupportedFormat(&'static str),
    UnsupportedMedium,
    MissingImage,
    BudgetExceeded,
    InvalidParameters(&'static str),
}

impl std::fmt::Display for GraphicsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidBase64 => write!(f, "invalid base64 payload"),
            Self::PayloadTooLarge => write!(f, "graphics payload exceeds safety cap"),
            Self::InvalidZlib(msg) => write!(f, "invalid zlib stream: {msg}"),
            Self::DecompressionLimitExceeded => write!(f, "decompressed size exceeds safety cap"),
            Self::InvalidPng(msg) => write!(f, "invalid PNG image: {msg}"),
            Self::InvalidBmp(msg) => write!(f, "invalid BMP image: {msg}"),
            Self::InvalidDimensions => write!(f, "image dimensions exceed safety bounds"),
            Self::UnsupportedFormat(msg) => write!(f, "unsupported image format: {msg}"),
            Self::UnsupportedMedium => write!(f, "unsupported transmission medium"),
            Self::MissingImage => write!(f, "referenced image id not found"),
            Self::BudgetExceeded => write!(f, "image exceeds session graphics memory budget"),
            Self::InvalidParameters(msg) => write!(f, "invalid graphics parameters: {msg}"),
        }
    }
}

impl std::error::Error for GraphicsError {}

/// Cursor movement requested after placing an inline image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CursorAdvance {
    /// Number of linefeeds to emit through `TermProxy` (scrolling the terminal naturally).
    pub(crate) linefeeds: usize,
    /// Target 0-indexed column to move the cursor to after linefeeds (`None` keeps column).
    pub(crate) target_col: Option<usize>,
}

/// Outcome of handling a Kitty APC, Sixel DCS, or iTerm2 OSC 1337 graphics sequence.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct GraphicsCommandOutcome {
    /// `true` when visible image state or placements changed.
    pub(crate) mutated: bool,
    /// Optional wire response to enqueue back to the PTY (e.g. Kitty `a=q` / `OK` reply).
    pub(crate) pty_reply: Option<Vec<u8>>,
    /// Optional cursor movement to apply through `TermProxy`.
    pub(crate) cursor_advance: Option<CursorAdvance>,
}

/// Terminal grid context needed when placing an inline image at the active cursor.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PlacementContext {
    pub(crate) cursor_abs_line: u64,
    pub(crate) cursor_col: usize,
    pub(crate) abs_line_zero: u64,
    pub(crate) screen_cols: usize,
    pub(crate) screen_rows: usize,
    pub(crate) cell_width_px: u16,
    pub(crate) cell_height_px: u16,
    pub(crate) in_alt_screen: bool,
}

impl PlacementContext {
    #[inline]
    pub(super) fn effective_cell_px(self) -> (u32, u32) {
        let cw = if self.cell_width_px > 0 {
            u32::from(self.cell_width_px)
        } else {
            DEFAULT_CELL_WIDTH_PX
        };
        let ch = if self.cell_height_px > 0 {
            u32::from(self.cell_height_px)
        } else {
            DEFAULT_CELL_HEIGHT_PX
        };
        (cw, ch)
    }
}

/// Computes `(cols, rows)` cell spans preserving aspect ratio when only one or neither
/// dimension is specified.
pub(super) fn compute_cell_span(
    img_w: u32,
    img_h: u32,
    req_cols: Option<usize>,
    req_rows: Option<usize>,
    cell_w: u32,
    cell_h: u32,
    preserve_aspect: bool,
) -> (usize, usize) {
    let cw = f64::from(cell_w.max(1));
    let ch = f64::from(cell_h.max(1));
    let iw = f64::from(img_w.max(1));
    let ih = f64::from(img_h.max(1));

    match (req_cols, req_rows) {
        (Some(c), Some(r)) => (c.max(1), r.max(1)),
        (Some(c), None) => {
            let cols = c.max(1);
            let rows = if preserve_aspect {
                f64_ceil_to_usize((cols as f64 * cw * ih) / (iw * ch))
            } else {
                f64_ceil_to_usize(ih / ch)
            };
            (cols, rows.max(1))
        }
        (None, Some(r)) => {
            let rows = r.max(1);
            let cols = if preserve_aspect {
                f64_ceil_to_usize((rows as f64 * ch * iw) / (ih * cw))
            } else {
                f64_ceil_to_usize(iw / cw)
            };
            (cols.max(1), rows)
        }
        (None, None) => {
            let cols = f64_ceil_to_usize(iw / cw).max(1);
            let rows = f64_ceil_to_usize(ih / ch).max(1);
            (cols, rows)
        }
    }
}

// ============================================================================
// Bounded LRU Inline Graphics Store
// ============================================================================

pub(super) struct StoredImage {
    pub(super) data: Arc<InlineImageData>,
    pub(super) last_access_tick: u64,
    pub(super) animation: Option<ImageAnimation>,
}

impl StoredImage {
    #[inline]
    pub(super) fn total_bytes(&self) -> usize {
        self.data.byte_len().saturating_add(
            self.animation
                .as_ref()
                .map_or(0, ImageAnimation::extra_bytes),
        )
    }

    #[inline]
    pub(super) fn active_data(&self) -> Arc<InlineImageData> {
        self.animation
            .as_ref()
            .map_or_else(|| Arc::clone(&self.data), |a| a.active_image(&self.data))
    }
}

/// Per-session bounded LRU store for decoded inline terminal images, scrollback-anchored
/// grid placements, Kitty `U=1` virtual placements, and basic animation frames.
pub struct InlineGraphicsStore {
    pub(super) max_bytes: usize,
    pub(super) used_bytes: usize,
    pub(super) access_tick: u64,
    pub(super) revision: u64,
    pub(super) next_image_revision: u64,
    pub(super) next_auto_image_id: u32,
    pub(super) next_auto_placement_id: u32,
    pub(super) images: FxHashMap<u32, StoredImage>,
    pub(super) primary_placements: Vec<ImagePlacement>,
    pub(super) alt_placements: Vec<ImagePlacement>,
    pub(super) virtual_placements: FxHashMap<(u32, u32), VirtualPlacement>,
    in_alt_screen: bool,
    pending_kitty: Option<PendingKittyTransfer>,
}

impl Default for InlineGraphicsStore {
    fn default() -> Self {
        Self::new(DEFAULT_GRAPHICS_MEMORY_BUDGET)
    }
}

impl InlineGraphicsStore {
    /// Creates an empty store with the given per-session byte budget.
    pub fn new(max_bytes: usize) -> Self {
        Self {
            max_bytes,
            used_bytes: 0,
            access_tick: 0,
            revision: 0,
            next_image_revision: 1,
            next_auto_image_id: 1,
            next_auto_placement_id: 1,
            images: HashMap::default(),
            primary_placements: Vec::new(),
            alt_placements: Vec::new(),
            virtual_placements: HashMap::default(),
            in_alt_screen: false,
            pending_kitty: None,
        }
    }

    /// Monotonic revision counter bumped whenever images or placements change.
    #[inline]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Total decoded RGBA8 bytes currently stored in this session (including animation frames).
    #[inline]
    pub const fn used_bytes(&self) -> usize {
        self.used_bytes
    }

    /// Configured maximum decoded byte budget for this session.
    #[inline]
    pub const fn max_bytes(&self) -> usize {
        self.max_bytes
    }

    /// Updates the session byte budget and evicts least-recently-used images if over budget.
    pub fn set_max_bytes(&mut self, max_bytes: usize) {
        self.max_bytes = max_bytes;
        if self.used_bytes > self.max_bytes {
            self.evict_lru_to_fit(0);
            self.bump_revision();
        }
    }

    /// Number of decoded images retained in LRU storage.
    #[inline]
    pub fn image_count(&self) -> usize {
        self.images.len()
    }

    /// Returns `true` when the active screen has any standard or virtual (`U=1`) placements.
    #[inline]
    pub fn has_active_placements(&self) -> bool {
        !self.active_placements().is_empty() || !self.virtual_placements.is_empty()
    }

    /// Returns `true` when any Kitty `U=1` Unicode virtual placements are registered.
    #[inline]
    pub fn has_virtual_placements(&self) -> bool {
        !self.virtual_placements.is_empty()
    }

    /// Looks up the active frame of a stored image by ID without mutating LRU recency.
    #[inline]
    pub fn get_image(&self, image_id: u32) -> Option<Arc<InlineImageData>> {
        self.images.get(&image_id).map(StoredImage::active_data)
    }

    /// Returns the number of animation frames stored for `image_id` (`1` for static images).
    pub fn frame_count(&self, image_id: u32) -> usize {
        self.images.get(&image_id).map_or(0, |e| {
            e.animation.as_ref().map_or(1, ImageAnimation::frame_count)
        })
    }

    /// Returns the current playback state of `image_id`.
    pub fn animation_state(&self, image_id: u32) -> Option<AnimationPlaybackState> {
        self.images.get(&image_id).map(|e| {
            e.animation
                .as_ref()
                .map_or(AnimationPlaybackState::Stopped, |a| a.state)
        })
    }

    /// Returns the earliest wall-clock deadline when any actively placed running animation
    /// needs its next frame swap, or `None` when paused/stopped/idle (zero idle wakeups!).
    pub fn next_animation_deadline(&self) -> Option<Instant> {
        let mut earliest: Option<Instant> = None;
        for (&image_id, entry) in &self.images {
            let Some(anim) = &entry.animation else {
                continue;
            };
            let Some(deadline) = anim.next_frame_at else {
                continue;
            };
            let is_placed = self
                .active_placements()
                .iter()
                .any(|p| p.image_id == image_id)
                || self
                    .virtual_placements
                    .keys()
                    .any(|&(iid, _)| iid == image_id);
            if !is_placed {
                continue;
            }
            earliest = Some(match earliest {
                Some(prev) => prev.min(deadline),
                None => deadline,
            });
        }
        earliest
    }

    /// Advances all due running animations at `now`, returning `true` when any active frame
    /// changed (callers only repaint when `true`).
    pub fn advance_animations(&mut self, now: Instant) -> bool {
        let mut any_changed = false;
        for entry in self.images.values_mut() {
            if let Some(anim) = entry.animation.as_mut()
                && anim.advance(now)
            {
                any_changed = true;
            }
        }
        if any_changed {
            self.bump_revision();
        }
        any_changed
    }

    #[inline]
    pub(super) fn active_placements(&self) -> &[ImagePlacement] {
        if self.in_alt_screen {
            &self.alt_placements
        } else {
            &self.primary_placements
        }
    }

    #[inline]
    pub(super) fn active_placements_mut(&mut self) -> &mut Vec<ImagePlacement> {
        if self.in_alt_screen {
            &mut self.alt_placements
        } else {
            &mut self.primary_placements
        }
    }

    #[inline]
    pub(super) fn next_tick(&mut self) -> u64 {
        self.access_tick = self.access_tick.saturating_add(1);
        self.access_tick
    }

    #[inline]
    pub(super) fn bump_revision(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    fn allocate_image_id(&mut self) -> u32 {
        loop {
            let id = self.next_auto_image_id;
            self.next_auto_image_id = self.next_auto_image_id.wrapping_add(1).max(1);
            if !self.images.contains_key(&id) {
                return id;
            }
        }
    }

    pub(super) fn allocate_placement_id(&mut self) -> u32 {
        let id = self.next_auto_placement_id;
        self.next_auto_placement_id = self.next_auto_placement_id.wrapping_add(1).max(1);
        id
    }

    /// Evicts least-recently-used images until `self.used_bytes + needed_bytes <= self.max_bytes`.
    pub fn evict_lru_to_fit(&mut self, needed_bytes: usize) -> bool {
        if needed_bytes > self.max_bytes {
            return false;
        }
        while self.used_bytes.saturating_add(needed_bytes) > self.max_bytes {
            let Some((&lru_id, _)) = self
                .images
                .iter()
                .min_by_key(|(_, entry)| entry.last_access_tick)
            else {
                break;
            };
            self.remove_image_and_placements(lru_id);
        }
        self.used_bytes.saturating_add(needed_bytes) <= self.max_bytes
    }

    /// Evicts LRU images other than `keep_id` until `needed_bytes` fits within `self.max_bytes`.
    pub(super) fn evict_lru_excluding(&mut self, keep_id: u32, needed_bytes: usize) -> bool {
        while self.used_bytes.saturating_add(needed_bytes) > self.max_bytes {
            let Some((&lru_id, _)) = self
                .images
                .iter()
                .filter(|&(&id, _)| id != keep_id)
                .min_by_key(|(_, entry)| entry.last_access_tick)
            else {
                break;
            };
            self.remove_image_and_placements(lru_id);
        }
        self.used_bytes.saturating_add(needed_bytes) <= self.max_bytes
    }

    fn remove_image_and_placements(&mut self, image_id: u32) -> bool {
        let removed_img = self.images.remove(&image_id);
        if let Some(entry) = &removed_img {
            self.used_bytes = self.used_bytes.saturating_sub(entry.total_bytes());
        }
        let before_p = self.primary_placements.len();
        let before_a = self.alt_placements.len();
        let before_v = self.virtual_placements.len();
        self.primary_placements.retain(|p| p.image_id != image_id);
        self.alt_placements.retain(|p| p.image_id != image_id);
        self.virtual_placements
            .retain(|&(iid, _), _| iid != image_id);
        removed_img.is_some()
            || self.primary_placements.len() != before_p
            || self.alt_placements.len() != before_a
            || self.virtual_placements.len() != before_v
    }

    pub(super) fn store_image(
        &mut self,
        requested_id: u32,
        format: InlineImageFormat,
        width_px: u32,
        height_px: u32,
        rgba: Vec<u8>,
    ) -> Result<Arc<InlineImageData>, GraphicsError> {
        let needed = rgba.len();
        if needed > MAX_INLINE_IMAGE_BYTES || needed > self.max_bytes {
            return Err(GraphicsError::BudgetExceeded);
        }

        let image_id = if requested_id != 0 {
            requested_id
        } else {
            self.allocate_image_id()
        };

        // If replacing an existing ID, release its old bytes (including any animation frames).
        if let Some(prev) = self.images.remove(&image_id) {
            self.used_bytes = self.used_bytes.saturating_sub(prev.total_bytes());
        }

        if !self.evict_lru_to_fit(needed) {
            return Err(GraphicsError::BudgetExceeded);
        }

        let content_rev = self.next_image_revision;
        self.next_image_revision = self.next_image_revision.saturating_add(1);
        let data = InlineImageData::new(image_id, content_rev, format, width_px, height_px, rgba)
            .ok_or(GraphicsError::InvalidDimensions)?;
        let arc = Arc::new(data);
        let tick = self.next_tick();
        self.used_bytes = self.used_bytes.saturating_add(arc.byte_len());
        self.images.insert(
            image_id,
            StoredImage {
                data: Arc::clone(&arc),
                last_access_tick: tick,
                animation: None,
            },
        );
        Ok(arc)
    }

    pub(super) fn insert_placement(&mut self, placement: ImagePlacement) {
        let list = self.active_placements_mut();
        if let Some(existing) = list
            .iter_mut()
            .find(|p| p.image_id == placement.image_id && p.placement_id == placement.placement_id)
        {
            *existing = placement;
        } else {
            if list.len() >= MAX_INLINE_PLACEMENTS {
                let overflow = list.len() + 1 - MAX_INLINE_PLACEMENTS;
                list.drain(0..overflow);
            }
            list.push(placement);
        }
        self.bump_revision();
    }

    pub(super) fn insert_virtual_placement(&mut self, vp: VirtualPlacement) {
        let key = (vp.image_id, vp.placement_id);
        if self.virtual_placements.len() >= MAX_INLINE_PLACEMENTS
            && !self.virtual_placements.contains_key(&key)
            && let Some(&evict_key) = self.virtual_placements.keys().next()
        {
            self.virtual_placements.remove(&evict_key);
        }
        self.virtual_placements.insert(key, vp);
        self.bump_revision();
    }

    /// Synchronizes alt-screen mode; entering or leaving alt screen clears alt-screen placements.
    pub fn set_alt_screen(&mut self, in_alt: bool) {
        if self.in_alt_screen != in_alt {
            self.in_alt_screen = in_alt;
            self.alt_placements.clear();
            self.pending_kitty = None;
            self.bump_revision();
        }
    }

    /// Clears all images, placements, and pending chunked transfers (called on full RIS reset).
    pub fn clear_all(&mut self) {
        let had_any = !self.images.is_empty()
            || !self.primary_placements.is_empty()
            || !self.alt_placements.is_empty()
            || !self.virtual_placements.is_empty()
            || self.pending_kitty.is_some();
        self.images.clear();
        self.primary_placements.clear();
        self.alt_placements.clear();
        self.virtual_placements.clear();
        self.pending_kitty = None;
        self.used_bytes = 0;
        if had_any {
            self.bump_revision();
        }
    }

    /// Clears placements intersecting the live screen viewport (called on `CSI 2 J` / `ClearMode::All`).
    pub fn clear_viewport(&mut self, abs_line_zero: u64, screen_rows: usize) {
        if self.in_alt_screen {
            if !self.alt_placements.is_empty() {
                self.alt_placements.clear();
                self.bump_revision();
            }
            return;
        }
        let vp_top = u64_to_i64_sat(abs_line_zero);
        let vp_bottom_excl = vp_top.saturating_add(usize_to_i64_sat(screen_rows));
        let before = self.primary_placements.len();
        self.primary_placements
            .retain(|p| p.abs_bottom_excl() <= vp_top || p.abs_row >= vp_bottom_excl);
        if self.primary_placements.len() != before {
            self.bump_revision();
        }
    }

    /// Prunes scrollback placements strictly above `abs_line_zero` (called on `CSI 3 J` / `ClearMode::Saved`).
    pub fn prune_before(&mut self, abs_line_zero: u64) {
        let cutoff = u64_to_i64_sat(abs_line_zero);
        let before = self.primary_placements.len();
        self.primary_placements
            .retain(|p| p.abs_bottom_excl() > cutoff);
        if self.primary_placements.len() != before {
            self.bump_revision();
        }
    }

    /// Prunes primary-screen placements whose bottom edge scrolled past the oldest retained
    /// scrollback line.
    pub fn prune_scrollback(&mut self, oldest_retained_abs_line: u64) {
        if self.primary_placements.is_empty() {
            return;
        }
        let oldest = u64_to_i64_sat(oldest_retained_abs_line);
        let before = self.primary_placements.len();
        self.primary_placements
            .retain(|p| p.abs_bottom_excl() > oldest);
        if self.primary_placements.len() != before {
            self.bump_revision();
        }
    }

    /// Projects active-screen placements intersecting `[abs_top_line .. abs_top_line + viewport_rows)`
    /// sorted by ascending `(z_index, placement_id)`.
    pub fn visible_placements(
        &self,
        abs_top_line: u64,
        viewport_rows: usize,
    ) -> Vec<VisibleImagePlacement> {
        let active = self.active_placements();
        if active.is_empty() || viewport_rows == 0 {
            return Vec::new();
        }

        let top = u64_to_i64_sat(abs_top_line);
        let vp_rows_i64 = usize_to_i64_sat(viewport_rows);
        let mut visible = Vec::new();

        for p in active {
            let rel_top = p.abs_row - top;
            let rel_bottom_excl = rel_top + usize_to_i64_sat(p.rows);
            if rel_bottom_excl <= 0 || rel_top >= vp_rows_i64 {
                continue;
            }
            let Some(stored) = self.images.get(&p.image_id) else {
                continue;
            };
            let img_arc = stored.active_data();
            let Some(source_rect) = p
                .source_rect
                .clamp_to_image(img_arc.width_px, img_arc.height_px)
            else {
                continue;
            };

            let clipped_top_rows = i64_to_usize_sat(-rel_top);
            let clipped_bottom_rows = i64_to_usize_sat(rel_bottom_excl - vp_rows_i64);
            let visible_start_row = i64_to_usize_sat(rel_top);
            let visible_end_row = i64_to_usize_sat(rel_bottom_excl.min(vp_rows_i64));
            let viewport_row =
                i32::try_from(rel_top).unwrap_or(if rel_top < 0 { i32::MIN } else { i32::MAX });

            visible.push(VisibleImagePlacement {
                placement_id: p.placement_id,
                image_id: p.image_id,
                content_revision: img_arc.content_revision,
                image: img_arc,
                viewport_row,
                col: p.col,
                cols: p.cols,
                rows: p.rows,
                pixel_offset_x: p.pixel_offset_x,
                pixel_offset_y: p.pixel_offset_y,
                source_rect,
                clip: VisibleImageClip {
                    clipped_top_rows,
                    clipped_bottom_rows,
                    visible_start_row,
                    visible_end_row,
                },
                z_index: p.z_index,
                preserve_aspect_ratio: p.preserve_aspect_ratio,
            });
        }

        visible.sort_by_key(|v| (v.z_index, v.placement_id));
        visible
    }

    /// Projects both standard placements and Kitty `U=1` Unicode placeholder cells visible
    /// in the viewport, sorted by ascending `(z_index, placement_id)`.
    pub fn visible_placements_with_grid<'a, F>(
        &self,
        abs_top_line: u64,
        viewport_rows: usize,
        viewport_cols: usize,
        cell_at: F,
    ) -> Vec<VisibleImagePlacement>
    where
        F: FnMut(usize, usize) -> PlaceholderCellInput<'a>,
    {
        let mut visible = self.visible_placements(abs_top_line, viewport_rows);
        if !self.virtual_placements.is_empty() {
            let virtual_vis = placeholders::project_virtual_placements(
                viewport_rows,
                viewport_cols,
                &self.virtual_placements,
                cell_at,
                |image_id| self.get_image(image_id),
            );
            visible.extend(virtual_vis);
            visible.sort_by_key(|v| (v.z_index, v.placement_id));
        }
        visible
    }

    /// Projects visible placements into a shared `Arc<[VisibleImagePlacement]>`, returning the
    /// static zero-allocation sentinel when none are visible.
    pub fn visible_placements_arc(
        &self,
        abs_top_line: u64,
        viewport_rows: usize,
    ) -> Arc<[VisibleImagePlacement]> {
        let list = self.visible_placements(abs_top_line, viewport_rows);
        if list.is_empty() {
            empty_visible_images()
        } else {
            Arc::from(list)
        }
    }

    /// Projects both standard and `U=1` Unicode-placeholder placements into a shared `Arc` slice.
    pub fn visible_placements_with_grid_arc<'a, F>(
        &self,
        abs_top_line: u64,
        viewport_rows: usize,
        viewport_cols: usize,
        cell_at: F,
    ) -> Arc<[VisibleImagePlacement]>
    where
        F: FnMut(usize, usize) -> PlaceholderCellInput<'a>,
    {
        let list =
            self.visible_placements_with_grid(abs_top_line, viewport_rows, viewport_cols, cell_at);
        if list.is_empty() {
            empty_visible_images()
        } else {
            Arc::from(list)
        }
    }

    // ------------------------------------------------------------------------
    // Sixel & iTerm2 Protocol Entry Points
    // ------------------------------------------------------------------------

    /// Processes a DEC Sixel DCS payload (`dcs_params` = before `q`, `body` = after `q`).
    pub(crate) fn handle_sixel_dcs(
        &mut self,
        dcs_params: &[u8],
        body: &[u8],
        ctx: PlacementContext,
    ) -> GraphicsCommandOutcome {
        self.in_alt_screen = ctx.in_alt_screen;
        let Ok(decoded) = decode_sixel(dcs_params, body) else {
            return GraphicsCommandOutcome::default();
        };
        let Ok(stored) = self.store_image(
            0,
            InlineImageFormat::Sixel,
            decoded.width_px,
            decoded.height_px,
            decoded.rgba,
        ) else {
            return GraphicsCommandOutcome::default();
        };

        let (cell_w, cell_h) = ctx.effective_cell_px();
        let (cols, rows) = compute_cell_span(
            stored.width_px,
            stored.height_px,
            None,
            None,
            cell_w,
            cell_h,
            true,
        );
        let placement_id = self.allocate_placement_id();
        self.insert_placement(ImagePlacement {
            placement_id,
            image_id: stored.id,
            abs_row: u64_to_i64_sat(ctx.cursor_abs_line),
            col: ctx.cursor_col,
            cols,
            rows,
            pixel_offset_x: 0,
            pixel_offset_y: 0,
            source_rect: ImageSourceRect::full(stored.width_px, stored.height_px),
            z_index: 0,
            preserve_aspect_ratio: true,
        });

        let linefeeds = if decoded.ended_with_newline {
            rows
        } else {
            rows.saturating_sub(1)
        };
        GraphicsCommandOutcome {
            mutated: true,
            pty_reply: None,
            cursor_advance: Some(CursorAdvance {
                linefeeds,
                target_col: Some(0),
            }),
        }
    }

    /// Processes an iTerm2 `OSC 1337;File=[args]:<base64>` payload (slice after `1337;`).
    pub(crate) fn handle_iterm2_osc1337(
        &mut self,
        payload: &[u8],
        ctx: PlacementContext,
    ) -> GraphicsCommandOutcome {
        self.in_alt_screen = ctx.in_alt_screen;
        let Some((args, b64_bytes)) = parse_iterm2_file_payload(payload) else {
            return GraphicsCommandOutcome::default();
        };
        if !args.inline {
            return GraphicsCommandOutcome::default();
        }
        if args
            .size
            .is_some_and(|declared| declared > MAX_GRAPHICS_PAYLOAD_BYTES)
        {
            return GraphicsCommandOutcome::default();
        }
        let Ok(raw_bytes) = decode_base64_bounded(b64_bytes, MAX_GRAPHICS_PAYLOAD_BYTES) else {
            return GraphicsCommandOutcome::default();
        };

        let decoded = if raw_bytes.starts_with(&PNG_SIGNATURE) {
            decode_png(&raw_bytes)
        } else if raw_bytes.starts_with(b"BM") {
            decode_bmp(&raw_bytes)
        } else {
            return GraphicsCommandOutcome::default();
        };

        let Ok((width_px, height_px, rgba)) = decoded else {
            return GraphicsCommandOutcome::default();
        };
        let Ok(stored) = self.store_image(0, InlineImageFormat::ITerm2, width_px, height_px, rgba)
        else {
            return GraphicsCommandOutcome::default();
        };

        let (cell_w, cell_h) = ctx.effective_cell_px();
        let req_cols = args.width.resolve_cells(cell_w, ctx.screen_cols);
        let req_rows = args.height.resolve_cells(cell_h, ctx.screen_rows);
        let (cols, rows) = compute_cell_span(
            stored.width_px,
            stored.height_px,
            req_cols,
            req_rows,
            cell_w,
            cell_h,
            args.preserve_aspect_ratio,
        );

        let placement_id = self.allocate_placement_id();
        self.insert_placement(ImagePlacement {
            placement_id,
            image_id: stored.id,
            abs_row: u64_to_i64_sat(ctx.cursor_abs_line),
            col: ctx.cursor_col,
            cols,
            rows,
            pixel_offset_x: 0,
            pixel_offset_y: 0,
            source_rect: ImageSourceRect::full(stored.width_px, stored.height_px),
            z_index: 0,
            preserve_aspect_ratio: args.preserve_aspect_ratio,
        });

        let max_col = ctx.screen_cols.saturating_sub(1);
        GraphicsCommandOutcome {
            mutated: true,
            pty_reply: None,
            cursor_advance: Some(CursorAdvance {
                linefeeds: rows.saturating_sub(1),
                target_col: Some(ctx.cursor_col.saturating_add(cols).min(max_col)),
            }),
        }
    }
}
