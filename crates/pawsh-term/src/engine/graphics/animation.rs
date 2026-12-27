//! Kitty Graphics Protocol animation frame store, composition (`a=f`, `a=a`, `a=c`),
//! memory budget accounting, and zero-idle-wakeup deadline scheduling.

use std::sync::Arc;
use std::time::{Duration, Instant};

use pawsh_core::{InlineImageData, MAX_INLINE_IMAGE_BYTES};

use super::GraphicsError;

/// Default per-frame display gap when `z=` is omitted or `0` (per Kitty spec: 40 ms / 25 fps).
pub const DEFAULT_FRAME_GAP_MS: u32 = 40;
/// Minimum non-zero advancing interval (16 ms / ~60 fps) to avoid busy-spinning on tiny gaps.
const MIN_EFFECTIVE_GAP_MS: u32 = 16;
/// Hard ceiling on animation frames per image to bound metadata & memory overhead.
pub const MAX_ANIMATION_FRAMES_PER_IMAGE: usize = 512;

/// Playback state for a Kitty animated image (`a=a,s=1|2|3`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AnimationPlaybackState {
    #[default]
    Stopped,
    /// Waiting for additional frames (`s=2`): plays forward and pauses at the last frame.
    Loading,
    /// Actively looping/playing (`s=3`).
    Running,
}

/// One frame of a Kitty animated image (frame 1 = root image at index 0).
#[derive(Clone, Debug)]
pub(crate) struct AnimationFrame {
    pub(crate) data: Arc<InlineImageData>,
    /// Delay before advancing to the next frame in milliseconds (`0` = gapless).
    pub(crate) gap_ms: u32,
}

/// Per-image animation controller attached lazily to [`super::StoredImage`].
#[derive(Clone, Debug)]
pub(crate) struct ImageAnimation {
    /// Additional frames starting at 1-indexed frame 2 (index 0 in this Vec == frame 2).
    /// Keeping frame 1 inside `StoredImage::data` keeps static images zero-overhead.
    pub(crate) extra_frames: Vec<AnimationFrame>,
    /// Delay for frame 1 (root image) in milliseconds.
    pub(crate) root_gap_ms: u32,
    /// Currently displayed 0-based frame index (`0` = root image, `1..=extra_frames.len()` = extra).
    pub(crate) current_frame: usize,
    pub(crate) state: AnimationPlaybackState,
    /// Remaining loops before transitioning to `Stopped` (`None` = infinite loop).
    pub(crate) remaining_loops: Option<u32>,
    /// Wall-clock deadline for the next frame swap (`None` when stopped/paused -> ZERO idle wakeups).
    pub(crate) next_frame_at: Option<Instant>,
}

impl Default for ImageAnimation {
    fn default() -> Self {
        Self {
            extra_frames: Vec::new(),
            root_gap_ms: DEFAULT_FRAME_GAP_MS,
            current_frame: 0,
            state: AnimationPlaybackState::Stopped,
            remaining_loops: None,
            next_frame_at: None,
        }
    }
}

impl ImageAnimation {
    /// Total number of frames (1 = root-only static image).
    #[inline]
    pub(crate) fn frame_count(&self) -> usize {
        1 + self.extra_frames.len()
    }

    /// Total extra RGBA8 bytes owned by animation frames 2..=N.
    pub(crate) fn extra_bytes(&self) -> usize {
        self.extra_frames.iter().map(|f| f.data.byte_len()).sum()
    }

    /// Gap duration for 0-based frame index `idx`.
    #[inline]
    pub(crate) fn gap_ms_at(&self, idx: usize) -> u32 {
        if idx == 0 {
            self.root_gap_ms
        } else {
            self.extra_frames
                .get(idx - 1)
                .map_or(DEFAULT_FRAME_GAP_MS, |f| f.gap_ms)
        }
    }

    /// Sets gap duration for 1-indexed frame `frame_num`.
    pub(crate) fn set_gap_ms(&mut self, frame_num: u32, gap_ms: u32) -> bool {
        if frame_num == 1 {
            self.root_gap_ms = gap_ms;
            true
        } else if frame_num >= 2
            && let Some(frame) = self.extra_frames.get_mut((frame_num - 2) as usize)
        {
            frame.gap_ms = gap_ms;
            true
        } else {
            false
        }
    }

    /// Returns the currently displayed frame's image data given the root image.
    #[inline]
    pub(crate) fn active_image(&self, root: &Arc<InlineImageData>) -> Arc<InlineImageData> {
        if self.current_frame == 0 {
            Arc::clone(root)
        } else {
            self.extra_frames
                .get(self.current_frame - 1)
                .map_or_else(|| Arc::clone(root), |f| Arc::clone(&f.data))
        }
    }

    /// Looks up 1-indexed frame data (`1` = root, `2..=N` = extra frames).
    pub(crate) fn frame_data(
        &self,
        root: &Arc<InlineImageData>,
        frame_num: u32,
    ) -> Option<Arc<InlineImageData>> {
        if frame_num == 1 {
            Some(Arc::clone(root))
        } else if frame_num >= 2 {
            self.extra_frames
                .get((frame_num - 2) as usize)
                .map(|f| Arc::clone(&f.data))
        } else {
            None
        }
    }

    /// Converts Kitty `z=` gap parameter into milliseconds.
    #[inline]
    pub(crate) fn normalize_gap(raw_z: Option<i32>) -> u32 {
        match raw_z {
            None | Some(0) => DEFAULT_FRAME_GAP_MS,
            Some(z) if z < 0 => 0,
            Some(z) => u32::try_from(z).unwrap_or(DEFAULT_FRAME_GAP_MS),
        }
    }

    #[inline]
    fn effective_delay(gap_ms: u32) -> Duration {
        Duration::from_millis(u64::from(gap_ms.max(MIN_EFFECTIVE_GAP_MS)))
    }

    /// Schedules the next frame transition deadline based on current playback state.
    pub(crate) fn refresh_deadline(&mut self, now: Instant) {
        match self.state {
            AnimationPlaybackState::Stopped => {
                self.next_frame_at = None;
            }
            AnimationPlaybackState::Loading => {
                if self.current_frame + 1 < self.frame_count() {
                    let gap = self.gap_ms_at(self.current_frame);
                    self.next_frame_at = Some(now + Self::effective_delay(gap));
                } else {
                    // Waiting for more frames to arrive: no timer needed!
                    self.next_frame_at = None;
                }
            }
            AnimationPlaybackState::Running => {
                if self.frame_count() > 1 {
                    let gap = self.gap_ms_at(self.current_frame);
                    self.next_frame_at = Some(now + Self::effective_delay(gap));
                } else {
                    self.next_frame_at = None;
                }
            }
        }
    }

    /// Advances animation state if `now >= next_frame_at`, returning `true` when the displayed
    /// frame changed.
    pub(crate) fn advance(&mut self, now: Instant) -> bool {
        let Some(deadline) = self.next_frame_at else {
            return false;
        };
        if now < deadline {
            return false;
        }
        let total = self.frame_count();
        if total <= 1 {
            self.next_frame_at = None;
            return false;
        }

        let prev = self.current_frame;
        match self.state {
            AnimationPlaybackState::Stopped => {
                self.next_frame_at = None;
                return false;
            }
            AnimationPlaybackState::Loading => {
                if self.current_frame + 1 < total {
                    self.current_frame += 1;
                }
                self.refresh_deadline(now);
            }
            AnimationPlaybackState::Running => {
                let next = self.current_frame + 1;
                if next < total {
                    self.current_frame = next;
                    self.refresh_deadline(now);
                } else {
                    // Completed one pass through all frames.
                    match self.remaining_loops {
                        None => {
                            self.current_frame = 0;
                            self.refresh_deadline(now);
                        }
                        Some(0) => {
                            self.state = AnimationPlaybackState::Stopped;
                            self.next_frame_at = None;
                        }
                        Some(left) => {
                            self.remaining_loops = Some(left - 1);
                            if left - 1 == 0 {
                                // Final loop completed: stop on last frame or wrap once more?
                                // Kitty `v=2` plays 1 loop (1->last->stop), `v=3` plays 2 loops.
                                self.state = AnimationPlaybackState::Stopped;
                                self.next_frame_at = None;
                            } else {
                                self.current_frame = 0;
                                self.refresh_deadline(now);
                            }
                        }
                    }
                }
            }
        }
        self.current_frame != prev
    }
}

/// Blits `src` (`src_w x src_h` RGBA8) onto `dst` (`dst_w x dst_h` RGBA8) starting at
/// `(dst_x, dst_y)` from `(src_x, src_y)` for `rect_w x rect_h` pixels.
///
/// When `overwrite` is `true` (`X=1` / `C=1`), replaces destination pixels directly;
/// otherwise performs standard Porter-Duff source-over alpha compositing.
#[expect(
    clippy::too_many_arguments,
    reason = "2D rectangle blit requires explicit source/destination geometry and blend flag"
)]
pub(crate) fn compose_rgba_rect(
    dst: &mut [u8],
    dst_w: u32,
    dst_h: u32,
    dst_x: u32,
    dst_y: u32,
    src: &[u8],
    src_w: u32,
    src_h: u32,
    src_x: u32,
    src_y: u32,
    rect_w: u32,
    rect_h: u32,
    overwrite: bool,
) -> Result<(), GraphicsError> {
    let dw = dst_w as usize;
    let dh = dst_h as usize;
    let sw = src_w as usize;
    let sh = src_h as usize;
    if dst.len() < dw.saturating_mul(dh).saturating_mul(4)
        || src.len() < sw.saturating_mul(sh).saturating_mul(4)
    {
        return Err(GraphicsError::InvalidDimensions);
    }

    let copy_w = (rect_w as usize)
        .min(dw.saturating_sub(dst_x as usize))
        .min(sw.saturating_sub(src_x as usize));
    let copy_h = (rect_h as usize)
        .min(dh.saturating_sub(dst_y as usize))
        .min(sh.saturating_sub(src_y as usize));

    for row in 0..copy_h {
        let sy = src_y as usize + row;
        let dy = dst_y as usize + row;
        let s_row = (sy * sw + src_x as usize) * 4;
        let d_row = (dy * dw + dst_x as usize) * 4;
        if overwrite {
            let len = copy_w * 4;
            dst[d_row..d_row + len].copy_from_slice(&src[s_row..s_row + len]);
        } else {
            for col in 0..copy_w {
                let si = s_row + col * 4;
                let di = d_row + col * 4;
                let sa = u32::from(src[si + 3]);
                if sa == 255 {
                    dst[di..di + 4].copy_from_slice(&src[si..si + 4]);
                } else if sa > 0 {
                    let da = u32::from(dst[di + 3]);
                    let inv_sa = 255 - sa;
                    let out_a = sa + (da * inv_sa + 127) / 255;
                    if out_a == 0 {
                        dst[di..di + 4].fill(0);
                    } else {
                        for c in 0..3 {
                            let num = u32::from(src[si + c]) * sa * 255
                                + u32::from(dst[di + c]) * da * inv_sa;
                            let denom = out_a * 255;
                            let val = (num + denom / 2) / denom;
                            dst[di + c] = u8::try_from(val.min(255)).unwrap_or(255);
                        }
                        dst[di + 3] = u8::try_from(out_a.min(255)).unwrap_or(255);
                    }
                }
            }
        }
    }

    Ok(())
}

/// Validates that storing `new_total_for_image` bytes for one image (root + all animation frames)
/// does not exceed `MAX_INLINE_IMAGE_BYTES` or the session `max_bytes` budget.
#[inline]
pub(crate) fn check_image_animation_cap(
    new_total_for_image: usize,
    session_max_bytes: usize,
) -> Result<(), GraphicsError> {
    if new_total_for_image > MAX_INLINE_IMAGE_BYTES || new_total_for_image > session_max_bytes {
        return Err(GraphicsError::BudgetExceeded);
    }
    Ok(())
}
