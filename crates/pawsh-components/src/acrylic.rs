//! Real-time in-app frosted acrylic backdrop blur, micro-grain, and glass bevel depth.
//!
//! GPUI 0.3's `WindowBackgroundAppearance::Blurred` blurs content *behind* the OS window via the
//! platform compositor, while offering no in-scene `backdrop-filter: blur()`. [`AcrylicBackdrop`]
//! fills that gap for in-app floating modals, popovers, menus, tooltips, toasts, and docked
//! panels:
//!
//! - Floating surfaces sample a downsampled, edge-padded linear-light dual-scale Gaussian-blurred
//!   and vibrancy-equalized snapshot of the live workspace stored per-window in
//!   [`WindowBackdropBlurMap`], clipped to the surface's rounded corners via GPUI's SDF
//!   `paint_image` path, then layer a calibrated Oklab frosted tint gradient, 1:1 high-pass
//!   micro-grain texture, and rounded SDF inset glass bevels / volumetric edge scatter.
//! - Docked panels skip the opaque workspace snapshot so OS DWM Acrylic / macOS Vibrancy
//!   continues shining through cleanly, while receiving subtle 1:1 tiled frosted micro-grain and
//!   a razor-clean top inner architectural catchlight.
//! - Card surfaces receive subtle rounded SDF inset glass bevels.

use crate::tokens::ComponentTheme;
use gpui::{
    App, Bounds, BoxShadow, ColorSpace, Corners, Edges, Element, ElementId, Global,
    GlobalElementId, Hsla, InspectorElementId, LayoutId, Pixels, Position, RenderImage, Style,
    Window, fill, linear_color_stop, linear_gradient, point, px, rgba, size,
};
use image::{Frame, RgbaImage};
use smallvec::smallvec;
use std::collections::HashMap;
use std::panic::Location;
use std::sync::{Arc, OnceLock};

const NOISE_TEXTURE_SIZE: u32 = 384;

// Dedicated-texture (> 512px) high-pass frosted micro-grain dimensions so DirectX, WGPU, and
// Metal sprite atlases allocate dedicated textures with zero neighbor bleed or atlas fragmentation.
const GRAIN_KERNEL_SIZE: usize = 128;
const FLOATING_GRAIN_WIDTH: u32 = 1024;
const FLOATING_GRAIN_HEIGHT: u32 = 768;
const DOCKED_GRAIN_WIDTH: u32 = 1024;
const DOCKED_GRAIN_HEIGHT: u32 = 512;

/// Cached downsampled blurred workspace snapshot for a single GPUI window.
#[derive(Clone, Debug)]
pub struct BackdropBlurLayer {
    pub image: Option<Arc<RenderImage>>,
    pub viewport_bounds: Bounds<Pixels>,
    pub blur_radius: f32,
}

/// Multi-window global registry mapping [`gpui::WindowId`] to its current blurred workspace layer.
#[derive(Default)]
pub struct WindowBackdropBlurMap {
    layers: HashMap<gpui::WindowId, BackdropBlurLayer>,
}

impl Global for WindowBackdropBlurMap {}

impl WindowBackdropBlurMap {
    /// Installs or replaces the blurred backdrop layer for `window_id`, returning the superseded
    /// [`RenderImage`] (if any) so the caller can release it with `window.drop_image(...)`.
    pub fn set_window_layer(
        &mut self,
        window_id: gpui::WindowId,
        layer: BackdropBlurLayer,
    ) -> Option<Arc<RenderImage>> {
        self.layers
            .insert(window_id, layer)
            .and_then(|prev| prev.image)
    }

    /// Removes and returns the blurred backdrop image associated with `window_id`.
    pub fn remove_window_layer(&mut self, window_id: gpui::WindowId) -> Option<Arc<RenderImage>> {
        self.layers.remove(&window_id).and_then(|prev| prev.image)
    }

    /// Reads the blurred backdrop layer for `window_id`.
    #[must_use]
    pub fn get_window_layer(&self, window_id: gpui::WindowId) -> Option<&BackdropBlurLayer> {
        self.layers.get(&window_id)
    }
}

/// Visual layering mode for [`AcrylicBackdrop`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AcrylicSurfaceKind {
    /// Blocking modal sheet (e.g. Preferences, Command Palette, SSH Auth/Editor dialogs).
    FloatingModal,
    /// Floating popover, dropdown menu, completion list, toast, or tooltip.
    FloatingPopover,
    /// Docked structural chrome (titlebar, status bar, sidebars, drawers, accessory bars).
    DockedPanel,
    /// Subtle frosted card container inside modals or pages.
    CardSurface,
}

/// Computes 3 mixed-width separable box-blur radii whose combined variance closely matches a
/// Gaussian kernel with standard deviation `sigma` (Peter Kovesi's decomposition).
fn box_blur_radii_for_sigma(sigma: f32) -> [usize; 3] {
    let s = sigma.clamp(0.5, 36.0);
    let w_ideal = ((12.0 * s * s / 3.0) + 1.0).sqrt();
    let mut wl = w_ideal.floor() as usize;
    if wl.is_multiple_of(2) {
        wl = wl.saturating_sub(1);
    }
    wl = wl.max(1);
    let wu = wl + 2;
    let wl_f = wl as f32;
    let m_ideal = (12.0 * s * s - 3.0 * wl_f * wl_f - 12.0 * wl_f - 9.0) / (-4.0 * wl_f - 4.0);
    let r_lo = (wl - 1) / 2;
    let r_hi = (wu - 1) / 2;
    // Guarantee at least one non-zero pass when blur is requested.
    let max_m = if r_lo == 0 { 2.0 } else { 3.0 };
    let m = m_ideal.round().clamp(0.0, max_m) as usize;
    [
        if 0 < m { r_lo } else { r_hi },
        if 1 < m { r_lo } else { r_hi },
        if 2 < m { r_lo } else { r_hi },
    ]
}

fn downsample_2x_rgb(src: &[f32], w: usize, h: usize) -> (Vec<f32>, usize, usize) {
    let hw = (w / 2).max(1);
    let hh = (h / 2).max(1);
    let mut dst = vec![0.0f32; hw * hh * 3];
    for hy in 0..hh {
        let sy0 = (hy * 2).min(h - 1);
        let sy1 = (sy0 + 1).min(h - 1);
        let r0_base = sy0 * w * 3;
        let r1_base = sy1 * w * 3;
        let out_row = hy * hw * 3;
        for hx in 0..hw {
            let sx0 = (hx * 2).min(w - 1);
            let sx1 = (sx0 + 1).min(w - 1);
            let i00 = r0_base + sx0 * 3;
            let i01 = r0_base + sx1 * 3;
            let i10 = r1_base + sx0 * 3;
            let i11 = r1_base + sx1 * 3;
            let oi = out_row + hx * 3;
            dst[oi] = (src[i00] + src[i01] + src[i10] + src[i11]) * 0.25;
            dst[oi + 1] = (src[i00 + 1] + src[i01 + 1] + src[i10 + 1] + src[i11 + 1]) * 0.25;
            dst[oi + 2] = (src[i00 + 2] + src[i01 + 2] + src[i10 + 2] + src[i11 + 2]) * 0.25;
        }
    }
    (dst, hw, hh)
}

fn blend_upsampled_halo(
    primary: &mut [f32],
    halo: &[f32],
    w: usize,
    h: usize,
    hw: usize,
    hh: usize,
) {
    const HALO_WEIGHT: f32 = 0.22;
    const PRIMARY_WEIGHT: f32 = 1.0 - HALO_WEIGHT;
    let max_hx = (hw - 1) as f32;
    let max_hy = (hh - 1) as f32;
    let scale_x = hw as f32 / w as f32;
    let scale_y = hh as f32 / h as f32;

    for y in 0..h {
        let fy = ((y as f32 + 0.5) * scale_y - 0.5).clamp(0.0, max_hy);
        let y0 = fy.floor() as usize;
        let y1 = (y0 + 1).min(hh - 1);
        let ty = fy - y0 as f32;
        let inv_ty = 1.0 - ty;
        let row0 = y0 * hw * 3;
        let row1 = y1 * hw * 3;
        let dst_row = y * w * 3;

        for x in 0..w {
            let fx = ((x as f32 + 0.5) * scale_x - 0.5).clamp(0.0, max_hx);
            let x0 = fx.floor() as usize;
            let x1 = (x0 + 1).min(hw - 1);
            let tx = fx - x0 as f32;
            let inv_tx = 1.0 - tx;

            let w00 = inv_tx * inv_ty;
            let w01 = tx * inv_ty;
            let w10 = inv_tx * ty;
            let w11 = tx * ty;

            let i00 = row0 + x0 * 3;
            let i01 = row0 + x1 * 3;
            let i10 = row1 + x0 * 3;
            let i11 = row1 + x1 * 3;
            let di = dst_row + x * 3;

            for c in 0..3 {
                let sample = halo[i00 + c] * w00
                    + halo[i01 + c] * w01
                    + halo[i10 + c] * w10
                    + halo[i11 + c] * w11;
                primary[di + c] = primary[di + c] * PRIMARY_WEIGHT + sample * HALO_WEIGHT;
            }
        }
    }
}

fn blur_rgb_buffer(
    width: u32,
    height: u32,
    rgb_pixels: &[u8],
    blur_radius_px: f32,
    downscale_factor: f32,
) -> Option<Vec<f32>> {
    if width < 2 || height < 2 {
        return None;
    }
    let w = width as usize;
    let h = height as usize;
    let expected_len = w.checked_mul(h)?.checked_mul(3)?;
    if rgb_pixels.len() != expected_len {
        return None;
    }

    if !blur_radius_px.is_finite() || blur_radius_px <= 0.5 {
        let mut passthrough = Vec::with_capacity(expected_len);
        for &channel in rgb_pixels {
            passthrough.push(f32::from(channel));
        }
        return Some(passthrough);
    }

    // Fast gamma-2.0 sRGB -> linear light conversion so bright highlights bloom cleanly instead
    // of collapsing into muddy dark sRGB averages.
    let inv_255 = 1.0 / 255.0;
    let mut src: Vec<f32> = Vec::with_capacity(expected_len);
    for &channel in rgb_pixels {
        let norm = f32::from(channel) * inv_255;
        src.push(norm * norm);
    }

    let scale = if downscale_factor.is_finite() && downscale_factor > 1.0 {
        downscale_factor
    } else {
        1.0
    };
    let sigma = (blur_radius_px / scale) * 0.92;
    let mut scratch = vec![0.0f32; expected_len];
    for radius in box_blur_radii_for_sigma(sigma) {
        if radius > 0 {
            box_blur_horizontal(&src, &mut scratch, w, h, radius);
            box_blur_vertical(&scratch, &mut src, w, h, radius);
        }
    }

    // Dual-scale subsurface scatter halo for creamy optical falloff on real frosted glass.
    if sigma >= 1.5 && w >= 8 && h >= 8 {
        let (mut wide, hw, hh) = downsample_2x_rgb(&src, w, h);
        let mut wide_scratch = vec![0.0f32; wide.len()];
        let wide_sigma = (sigma * 1.15).clamp(1.0, 24.0);
        let wide_radii = box_blur_radii_for_sigma(wide_sigma);
        for radius in &wide_radii[..2] {
            if *radius > 0 {
                box_blur_horizontal(&wide, &mut wide_scratch, hw, hh, *radius);
                box_blur_vertical(&wide_scratch, &mut wide, hw, hh, *radius);
            }
        }
        blend_upsampled_halo(&mut src, &wide, w, h, hw, hh);
    }

    // Convert linear light back to sRGB [0.0..=255.0].
    for v in &mut src {
        *v = v.clamp(0.0, 1.0).sqrt() * 255.0;
    }

    Some(src)
}

/// Builds a straight-alpha BGRA8 [`RenderImage`] by running a 3-pass mixed-width separable
/// sliding-window box blur (approximating a smooth Gaussian blur) over packed RGB8 input pixels.
///
/// Uses opaque alpha (`255`) so sharp underlying text never leaks through floating acrylic
/// surfaces, while GPUI's inherited `element_opacity` still fades enter/exit animations and
/// SDF rounded corners clip cleanly.
///
/// Returns `None` if dimensions are smaller than `2×2` or `rgb_pixels.len() != width * height * 3`.
#[must_use]
pub fn build_blurred_backdrop_image(
    width: u32,
    height: u32,
    rgb_pixels: &[u8],
    blur_radius_px: f32,
    downscale_factor: f32,
) -> Option<Arc<RenderImage>> {
    let src = blur_rgb_buffer(width, height, rgb_pixels, blur_radius_px, downscale_factor)?;
    let w = width as usize;
    let h = height as usize;

    // GPUI RenderImage requires straight (non-premultiplied) BGRA8 byte order!
    let mut bgra = Vec::with_capacity(w * h * 4);
    for px_rgb in src.as_chunks::<3>().0 {
        let r = px_rgb[0].round().clamp(0.0, 255.0) as u8;
        let g = px_rgb[1].round().clamp(0.0, 255.0) as u8;
        let b = px_rgb[2].round().clamp(0.0, 255.0) as u8;
        bgra.push(b);
        bgra.push(g);
        bgra.push(r);
        bgra.push(255);
    }

    let rgba_buf = RgbaImage::from_raw(width, height, bgra)?;
    Some(Arc::new(RenderImage::new(smallvec![Frame::new(rgba_buf)])))
}

/// Builds a `(width + 2) × (height + 2)` edge-replicated straight-BGRA8 [`RenderImage`] from
/// [`build_blurred_backdrop_image`]-equivalent Gaussian blur output.
///
/// The 1-texel clamped border prevents bilinear atlas bleeding from neighboring sprites when
/// packed into GPUI's shared polychrome texture atlas with `padding = 0`.
#[must_use]
pub fn build_blurred_backdrop_image_padded(
    width: u32,
    height: u32,
    rgb_pixels: &[u8],
    blur_radius_px: f32,
    downscale_factor: f32,
) -> Option<Arc<RenderImage>> {
    let src = blur_rgb_buffer(width, height, rgb_pixels, blur_radius_px, downscale_factor)?;
    let w = width as usize;
    let h = height as usize;
    let padded_w = width.checked_add(2)?;
    let padded_h = height.checked_add(2)?;

    let mut bgra = Vec::with_capacity(
        (padded_w as usize)
            .checked_mul(padded_h as usize)?
            .checked_mul(4)?,
    );
    for py in 0..padded_h {
        let sy = (py as usize).saturating_sub(1).min(h - 1);
        let row_base = sy * w * 3;
        for px_i in 0..padded_w {
            let sx = (px_i as usize).saturating_sub(1).min(w - 1);
            let idx = row_base + sx * 3;
            let r = src[idx].round().clamp(0.0, 255.0) as u8;
            let g = src[idx + 1].round().clamp(0.0, 255.0) as u8;
            let b = src[idx + 2].round().clamp(0.0, 255.0) as u8;
            bgra.push(b);
            bgra.push(g);
            bgra.push(r);
            bgra.push(255);
        }
    }

    let rgba_buf = RgbaImage::from_raw(padded_w, padded_h, bgra)?;
    Some(Arc::new(RenderImage::new(smallvec![Frame::new(rgba_buf)])))
}

/// R2 quasirandom triangular micro-dither in `[-0.5, +0.5]` (8-bit LSB units) to prevent smooth
/// dark-glass contour banding without visible repeating grid artifacts.
#[inline]
fn triangular_dither(x: usize, y: usize) -> f32 {
    let h1 = (x as f32 * 0.754_877_7 + y as f32 * 0.569_840_3).fract();
    let h2 = ((x.wrapping_add(17)) as f32 * 0.569_840_3
        + (y.wrapping_add(31)) as f32 * 0.754_877_7)
        .fract();
    (h1 + h2 - 1.0) * 0.5
}

/// Builds a `(width + 2) × (height + 2)` edge-replicated straight-BGRA8 [`RenderImage`] using
/// linear-light dual-scale Gaussian blur followed by a macOS Vibrancy + Fluent 2 Acrylic
/// perceptual saturation boost, additive luminosity equalization, and triangular anti-banding
/// dither.
///
/// Additive luminance shifting preserves chromatic saturation without clipping hue, preventing
/// blurred dark/light glass panels from turning muddy or chalky.
#[must_use]
pub fn build_vibrant_backdrop_image_padded(
    width: u32,
    height: u32,
    rgb_pixels: &[u8],
    blur_radius_px: f32,
    downscale_factor: f32,
    is_light: bool,
) -> Option<Arc<RenderImage>> {
    let mut src = blur_rgb_buffer(width, height, rgb_pixels, blur_radius_px, downscale_factor)?;
    let w = width as usize;
    let h = height as usize;
    let padded_w = width.checked_add(2)?;
    let padded_h = height.checked_add(2)?;

    let sat = if is_light { 1.24 } else { 1.42 };
    let inv_255 = 1.0 / 255.0;
    for px_rgb in src.as_chunks_mut::<3>().0 {
        let mut r = (px_rgb[0] * inv_255).clamp(0.0, 1.0);
        let mut g = (px_rgb[1] * inv_255).clamp(0.0, 1.0);
        let mut b = (px_rgb[2] * inv_255).clamp(0.0, 1.0);

        let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        r = (y + (r - y) * sat).clamp(0.0, 1.0);
        g = (y + (g - y) * sat).clamp(0.0, 1.0);
        b = (y + (b - y) * sat).clamp(0.0, 1.0);

        let target_y = if is_light {
            (0.14 + 0.86 * y).clamp(0.14, 1.0)
        } else {
            (0.032 + 0.84 * y).clamp(0.0, 0.88)
        };
        let delta = target_y - y;
        px_rgb[0] = (r + delta).clamp(0.0, 1.0) * 255.0;
        px_rgb[1] = (g + delta).clamp(0.0, 1.0) * 255.0;
        px_rgb[2] = (b + delta).clamp(0.0, 1.0) * 255.0;
    }

    let mut bgra = Vec::with_capacity(
        (padded_w as usize)
            .checked_mul(padded_h as usize)?
            .checked_mul(4)?,
    );
    for py in 0..padded_h {
        let sy = (py as usize).saturating_sub(1).min(h - 1);
        let row_base = sy * w * 3;
        for px_i in 0..padded_w {
            let sx = (px_i as usize).saturating_sub(1).min(w - 1);
            let idx = row_base + sx * 3;
            let d = triangular_dither(sx, sy);
            let r = (src[idx] + d).round().clamp(0.0, 255.0) as u8;
            let g = (src[idx + 1] + d).round().clamp(0.0, 255.0) as u8;
            let b = (src[idx + 2] + d).round().clamp(0.0, 255.0) as u8;
            bgra.push(b);
            bgra.push(g);
            bgra.push(r);
            bgra.push(255);
        }
    }

    let rgba_buf = RgbaImage::from_raw(padded_w, padded_h, bgra)?;
    Some(Arc::new(RenderImage::new(smallvec![Frame::new(rgba_buf)])))
}

fn box_blur_horizontal(src: &[f32], dst: &mut [f32], w: usize, h: usize, radius: usize) {
    let window_len = (radius * 2 + 1) as f32;
    let inv = 1.0 / window_len;
    let last_x = w - 1;

    for y in 0..h {
        let row_base = y * w * 3;
        let mut sum_r = src[row_base] * (radius as f32 + 1.0);
        let mut sum_g = src[row_base + 1] * (radius as f32 + 1.0);
        let mut sum_b = src[row_base + 2] * (radius as f32 + 1.0);
        for dx in 1..=radius {
            let sx = dx.min(last_x);
            let idx = row_base + sx * 3;
            sum_r += src[idx];
            sum_g += src[idx + 1];
            sum_b += src[idx + 2];
        }

        for x in 0..w {
            let out_idx = row_base + x * 3;
            dst[out_idx] = sum_r * inv;
            dst[out_idx + 1] = sum_g * inv;
            dst[out_idx + 2] = sum_b * inv;

            let add_x = (x + radius + 1).min(last_x);
            let sub_x = x.saturating_sub(radius);
            let add_idx = row_base + add_x * 3;
            let sub_idx = row_base + sub_x * 3;
            sum_r += src[add_idx] - src[sub_idx];
            sum_g += src[add_idx + 1] - src[sub_idx + 1];
            sum_b += src[add_idx + 2] - src[sub_idx + 2];
        }
    }
}

fn box_blur_vertical(src: &[f32], dst: &mut [f32], w: usize, h: usize, radius: usize) {
    let window_len = (radius * 2 + 1) as f32;
    let inv = 1.0 / window_len;
    let stride = w * 3;
    let last_y = h - 1;

    // Row-major sliding-window accumulation keeps every read/write contiguous in L1 cache.
    let mut sums = vec![[0.0f32; 3]; w];
    let first_scale = radius as f32 + 1.0;
    for (x, sum) in sums.iter_mut().enumerate() {
        let idx = x * 3;
        sum[0] = src[idx] * first_scale;
        sum[1] = src[idx + 1] * first_scale;
        sum[2] = src[idx + 2] * first_scale;
    }
    for dy in 1..=radius {
        let row_base = dy.min(last_y) * stride;
        for (x, sum) in sums.iter_mut().enumerate() {
            let idx = row_base + x * 3;
            sum[0] += src[idx];
            sum[1] += src[idx + 1];
            sum[2] += src[idx + 2];
        }
    }

    for y in 0..h {
        let out_base = y * stride;
        let add_base = (y + radius + 1).min(last_y) * stride;
        let sub_base = y.saturating_sub(radius) * stride;
        for (x, sum) in sums.iter_mut().enumerate() {
            let col = x * 3;
            let out_idx = out_base + col;
            dst[out_idx] = sum[0] * inv;
            dst[out_idx + 1] = sum[1] * inv;
            dst[out_idx + 2] = sum[2] * inv;

            let add_idx = add_base + col;
            let sub_idx = sub_base + col;
            sum[0] += src[add_idx] - src[sub_idx];
            sum[1] += src[add_idx + 1] - src[sub_idx + 1];
            sum[2] += src[add_idx + 2] - src[sub_idx + 2];
        }
    }
}

fn build_noise_image(alpha: u8) -> Arc<RenderImage> {
    let count = (NOISE_TEXTURE_SIZE as usize) * (NOISE_TEXTURE_SIZE as usize);
    let mut bgra = Vec::with_capacity(count * 4);
    let mut state: u32 = 0x9E37_79B9;
    for _ in 0..count {
        // Deterministic xorshift32 for crisp organic frosted-glass micro-grain.
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        let lum = (state >> 24) as u8;
        bgra.push(lum);
        bgra.push(lum);
        bgra.push(lum);
        bgra.push(alpha);
    }
    let rgba_buf = RgbaImage::from_raw(NOISE_TEXTURE_SIZE, NOISE_TEXTURE_SIZE, bgra)
        .expect("noise texture dimensions match buffer size");
    Arc::new(RenderImage::new(smallvec![Frame::new(rgba_buf)]))
}

/// Returns the lazily generated, tileable monochrome frosted acrylic micro-noise grain texture
/// in straight BGRA8 format (dark-theme subtle opacity baked directly into the alpha channel).
#[must_use]
pub fn acrylic_noise_image() -> Arc<RenderImage> {
    static NOISE: OnceLock<Arc<RenderImage>> = OnceLock::new();
    Arc::clone(NOISE.get_or_init(|| build_noise_image(9)))
}

/// Generates a seamless `128 × 128` high-pass (blue-noise-approximated) grain kernel normalized
/// to `[-1.0, 1.0]` by subtracting a periodic 3×3 Gaussian low-pass filter from deterministic
/// white noise. Suppresses low-frequency blotchiness so etched glass looks silky and organic.
fn build_high_pass_grain_kernel() -> Vec<f32> {
    let n = GRAIN_KERNEL_SIZE;
    let mut white = vec![0.0f32; n * n];
    let mut state: u32 = 0xA3C5_9AC3;
    for sample in &mut white {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        *sample = (state >> 8) as f32 * (1.0 / 16_777_215.0);
    }

    let mut hp = vec![0.0f32; n * n];
    let mut max_abs = 0.0f32;
    let mask = n - 1;
    for y in 0..n {
        let ym = y.wrapping_sub(1) & mask;
        let yp = (y + 1) & mask;
        for x in 0..n {
            let xm = x.wrapping_sub(1) & mask;
            let xp = (x + 1) & mask;
            let low = (white[ym * n + xm]
                + 2.0 * white[ym * n + x]
                + white[ym * n + xp]
                + 2.0 * white[y * n + xm]
                + 4.0 * white[y * n + x]
                + 2.0 * white[y * n + xp]
                + white[yp * n + xm]
                + 2.0 * white[yp * n + x]
                + white[yp * n + xp])
                * (1.0 / 16.0);
            let v = white[y * n + x] - low;
            hp[y * n + x] = v;
            let av = v.abs();
            if av > max_abs {
                max_abs = av;
            }
        }
    }

    if max_abs > 1e-6 {
        let inv = 1.0 / max_abs;
        for v in &mut hp {
            *v = (*v * inv).clamp(-1.0, 1.0);
        }
    }
    hp
}

fn build_frosted_grain_image(
    width: u32,
    height: u32,
    is_light: bool,
    docked: bool,
) -> Arc<RenderImage> {
    let kernel = build_high_pass_grain_kernel();
    let mask = GRAIN_KERNEL_SIZE - 1;
    let w = width as usize;
    let h = height as usize;
    let (pos_gain, pos_max, neg_gain, neg_max, neg_bgra): (f32, f32, f32, f32, [u8; 3]) =
        match (is_light, docked) {
            (false, false) => (7.5, 8.0, 5.5, 6.0, [0, 0, 0]),
            (true, false) => (9.0, 10.0, 6.5, 7.0, [120, 110, 105]),
            (false, true) => (5.0, 5.0, 3.8, 4.0, [0, 0, 0]),
            (true, true) => (6.0, 6.0, 4.5, 5.0, [120, 110, 105]),
        };

    let mut bgra = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let ky = (y & mask) * GRAIN_KERNEL_SIZE;
        for x in 0..w {
            let v = kernel[ky + (x & mask)];
            if v >= 0.0 {
                let a = (v * pos_gain).round().clamp(0.0, pos_max) as u8;
                bgra.extend_from_slice(&[255, 255, 255, a]);
            } else {
                let a = (-v * neg_gain).round().clamp(0.0, neg_max) as u8;
                bgra.extend_from_slice(&[neg_bgra[0], neg_bgra[1], neg_bgra[2], a]);
            }
        }
    }
    let rgba_buf = RgbaImage::from_raw(width, height, bgra)
        .expect("frosted grain dimensions match buffer size");
    Arc::new(RenderImage::new(smallvec![Frame::new(rgba_buf)]))
}

fn frosted_grain_image(is_light: bool, docked: bool) -> Arc<RenderImage> {
    static DARK_FLOATING: OnceLock<Arc<RenderImage>> = OnceLock::new();
    static LIGHT_FLOATING: OnceLock<Arc<RenderImage>> = OnceLock::new();
    static DARK_DOCKED: OnceLock<Arc<RenderImage>> = OnceLock::new();
    static LIGHT_DOCKED: OnceLock<Arc<RenderImage>> = OnceLock::new();
    match (is_light, docked) {
        (false, false) => Arc::clone(DARK_FLOATING.get_or_init(|| {
            build_frosted_grain_image(FLOATING_GRAIN_WIDTH, FLOATING_GRAIN_HEIGHT, false, false)
        })),
        (true, false) => Arc::clone(LIGHT_FLOATING.get_or_init(|| {
            build_frosted_grain_image(FLOATING_GRAIN_WIDTH, FLOATING_GRAIN_HEIGHT, true, false)
        })),
        (false, true) => Arc::clone(DARK_DOCKED.get_or_init(|| {
            build_frosted_grain_image(DOCKED_GRAIN_WIDTH, DOCKED_GRAIN_HEIGHT, false, true)
        })),
        (true, true) => Arc::clone(LIGHT_DOCKED.get_or_init(|| {
            build_frosted_grain_image(DOCKED_GRAIN_WIDTH, DOCKED_GRAIN_HEIGHT, true, true)
        })),
    }
}

/// Non-interactive GPUI element painting frosted acrylic blur, Oklab luminosity tint gradient,
/// 1:1 high-pass frosted micro-grain, and rounded SDF inset glass bevels inside its parent bounds.
///
/// Early-returns with zero draw calls when `theme.acrylic_blur` is `false`.
pub struct AcrylicBackdrop {
    kind: AcrylicSurfaceKind,
    base_color: Hsla,
    corner_radii: Corners<Pixels>,
    theme: ComponentTheme,
}

impl AcrylicBackdrop {
    #[must_use]
    pub fn new(kind: AcrylicSurfaceKind, base_color: Hsla, theme: &ComponentTheme) -> Self {
        Self {
            kind,
            base_color,
            corner_radii: Corners::default(),
            theme: *theme,
        }
    }

    pub fn radius(mut self, radius_px: f32) -> Self {
        let r = px(radius_px.max(0.0));
        self.corner_radii = Corners {
            top_left: r,
            top_right: r,
            bottom_right: r,
            bottom_left: r,
        };
        self
    }

    pub fn corner_radii(mut self, radii: Corners<Pixels>) -> Self {
        self.corner_radii = radii;
        self
    }
}

impl Element for AcrylicBackdrop {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = Style {
            position: Position::Absolute,
            inset: Edges::all(px(0.0).into()),
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if !self.theme.acrylic_blur || bounds.size.width <= px(0.5) || bounds.size.height <= px(0.5)
        {
            return;
        }

        let radii = self.corner_radii.clamp_radii_for_quad_size(bounds.size);
        let white_ink: Hsla = rgba(0xFFFF_FFFF).into();
        let dark_ink: Hsla = if self.theme.is_light {
            rgba(0x181C_2AFF).into()
        } else {
            rgba(0x0000_00FF).into()
        };

        match self.kind {
            AcrylicSurfaceKind::FloatingModal | AcrylicSurfaceKind::FloatingPopover => {
                let is_modal = self.kind == AcrylicSurfaceKind::FloatingModal;
                let window_id = window.window_handle().window_id();
                let cached = cx.try_global::<WindowBackdropBlurMap>().and_then(|map| {
                    let layer = map.get_window_layer(window_id)?;
                    let img = layer.image.as_ref()?;
                    Some((Arc::clone(img), layer.viewport_bounds))
                });
                let has_blur_image = cached.is_some();

                // 1) Cropped real-time blurred & vibrancy-equalized workspace snapshot.
                if let Some((img, viewport_bounds)) = cached {
                    let _ = window.paint_image(bounds, viewport_bounds, radii, img, 0, false);
                }

                // 2) Calibrated Oklab frosted luminosity tint gradient (lets real blur breathe).
                let base_a = self.base_color.a.clamp(0.40, 1.0);
                let chrome_a = self.theme.surface.a.clamp(0.40, 1.0);
                let (top_a, bot_a) = if has_blur_image {
                    match (self.theme.is_light, is_modal) {
                        (false, true) => (
                            (chrome_a * 0.72).clamp(0.54, 0.80),
                            (chrome_a * 0.82).clamp(0.64, 0.88),
                        ),
                        (false, false) => (
                            (chrome_a * 0.64).clamp(0.46, 0.74),
                            (chrome_a * 0.76).clamp(0.56, 0.82),
                        ),
                        (true, true) => (
                            (chrome_a * 0.78).clamp(0.64, 0.84),
                            (chrome_a * 0.85).clamp(0.72, 0.90),
                        ),
                        (true, false) => (
                            (chrome_a * 0.72).clamp(0.58, 0.80),
                            (chrome_a * 0.80).clamp(0.66, 0.86),
                        ),
                    }
                } else {
                    (base_a, base_a)
                };
                let (lift, settle) = if self.theme.is_light {
                    (0.015, 0.006)
                } else {
                    (0.022, 0.008)
                };
                let top_tint = Hsla {
                    l: (self.base_color.l + lift).min(1.0),
                    a: top_a,
                    ..self.base_color
                };
                let bot_tint = Hsla {
                    l: (self.base_color.l - settle).max(0.0),
                    a: bot_a,
                    ..self.base_color
                };
                window.paint_quad(
                    fill(
                        bounds,
                        linear_gradient(
                            180.0,
                            linear_color_stop(top_tint, 0.0),
                            linear_color_stop(bot_tint, 1.0),
                        )
                        .color_space(ColorSpace::Oklab),
                    )
                    .corner_radii(radii),
                );

                // 3) Single dedicated 1:1 high-pass frosted micro-grain pass (avoids seam rounding).
                let grain = frosted_grain_image(self.theme.is_light, false);
                let grain_bounds = Bounds::new(
                    bounds.origin,
                    size(
                        px(FLOATING_GRAIN_WIDTH as f32).max(bounds.size.width),
                        px(FLOATING_GRAIN_HEIGHT as f32).max(bounds.size.height),
                    ),
                );
                let _ = window.paint_image(bounds, grain_bounds, radii, grain, 0, false);

                // 4) Physical 3D rounded SDF glass bevels & volumetric edge scatter.
                if bounds.size.width > px(4.0) && bounds.size.height > px(4.0) {
                    let min_dim = f32::from(bounds.size.width).min(f32::from(bounds.size.height));
                    let mut inset_shadows = Vec::with_capacity(5);

                    // Top curved specular catchlight wrapping cleanly around rounded corners.
                    inset_shadows.push(BoxShadow {
                        color: white_ink.alpha(match (self.theme.is_light, is_modal) {
                            (false, true) => 0.16,
                            (false, false) => 0.18,
                            (true, true) => 0.82,
                            (true, false) => 0.88,
                        }),
                        offset: point(px(0.0), px(1.0)),
                        blur_radius: px(0.0),
                        spread_radius: px(0.0),
                        inset: true,
                    });

                    // All-around 1px luminous inner glass thickness rim.
                    inset_shadows.push(BoxShadow {
                        color: white_ink.alpha(if self.theme.is_light { 0.45 } else { 0.065 }),
                        offset: point(px(0.0), px(0.0)),
                        blur_radius: px(0.0),
                        spread_radius: px(1.0),
                        inset: true,
                    });

                    // Bottom curved subtle recessed chamfer.
                    inset_shadows.push(BoxShadow {
                        color: dark_ink.alpha(if self.theme.is_light { 0.07 } else { 0.22 }),
                        offset: point(px(0.0), px(-1.0)),
                        blur_radius: px(0.0),
                        spread_radius: px(0.0),
                        inset: true,
                    });

                    // Volumetric perimeter subsurface frosted scatter (skip on tiny tooltips).
                    if min_dim >= 36.0 {
                        let glow_blur = (min_dim * 0.14).clamp(6.0, 16.0);
                        inset_shadows.push(BoxShadow {
                            color: white_ink.alpha(if self.theme.is_light { 0.44 } else { 0.075 }),
                            offset: point(px(0.0), px(3.0)),
                            blur_radius: px(glow_blur),
                            spread_radius: px(-3.0),
                            inset: true,
                        });
                    }

                    // Soft bottom interior grounding weight.
                    if min_dim >= 56.0 {
                        let ground_blur = (min_dim * 0.10).clamp(6.0, 12.0);
                        inset_shadows.push(BoxShadow {
                            color: dark_ink.alpha(if self.theme.is_light { 0.05 } else { 0.14 }),
                            offset: point(px(0.0), px(-2.0)),
                            blur_radius: px(ground_blur),
                            spread_radius: px(-2.0),
                            inset: true,
                        });
                    }

                    window.paint_inset_shadows(bounds, radii, &inset_shadows);
                }
            }
            AcrylicSurfaceKind::DockedPanel => {
                // Keep OS DWM Acrylic / macOS Vibrancy visible through docked chrome; add subtle
                // 1:1 tiled frosted micro-grain (square corners so tile seams never round) and a
                // crisp 1px top architectural catchlight.
                let grain = frosted_grain_image(self.theme.is_light, true);
                let tile_w = px(DOCKED_GRAIN_WIDTH as f32);
                let tile_h = px(DOCKED_GRAIN_HEIGHT as f32);
                let max_x = bounds.origin.x + bounds.size.width;
                let max_y = bounds.origin.y + bounds.size.height;

                let mut ty = bounds.origin.y;
                while ty < max_y {
                    let h = (max_y - ty).min(tile_h);
                    let mut tx = bounds.origin.x;
                    while tx < max_x {
                        let w = (max_x - tx).min(tile_w);
                        let tile_bounds = Bounds::new(point(tx, ty), size(w, h));
                        let tile_img_bounds = Bounds::new(point(tx, ty), size(tile_w, tile_h));
                        let _ = window.paint_image(
                            tile_bounds,
                            tile_img_bounds,
                            Corners::default(),
                            Arc::clone(&grain),
                            0,
                            false,
                        );
                        tx += tile_w;
                    }
                    ty += tile_h;
                }

                if bounds.size.height > px(2.0) {
                    let rim = white_ink.alpha(if self.theme.is_light { 0.55 } else { 0.065 });
                    window.paint_quad(fill(
                        Bounds::new(bounds.origin, size(bounds.size.width, px(1.0))),
                        rim,
                    ));
                }
            }
            AcrylicSurfaceKind::CardSurface => {
                if bounds.size.width > px(4.0) && bounds.size.height > px(4.0) {
                    let card_bevels = [
                        BoxShadow {
                            color: white_ink.alpha(if self.theme.is_light { 0.65 } else { 0.10 }),
                            offset: point(px(0.0), px(1.0)),
                            blur_radius: px(0.0),
                            spread_radius: px(0.0),
                            inset: true,
                        },
                        BoxShadow {
                            color: white_ink.alpha(if self.theme.is_light { 0.30 } else { 0.04 }),
                            offset: point(px(0.0), px(0.0)),
                            blur_radius: px(0.0),
                            spread_radius: px(1.0),
                            inset: true,
                        },
                    ];
                    window.paint_inset_shadows(bounds, radii, &card_bevels);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_blurred_backdrop_image_validates_inputs_and_outputs_bgra() {
        assert!(build_blurred_backdrop_image(1, 4, &[0; 12], 12.0, 4.0).is_none());
        assert!(build_blurred_backdrop_image(4, 1, &[0; 12], 12.0, 4.0).is_none());
        assert!(build_blurred_backdrop_image(4, 4, &[0; 10], 12.0, 4.0).is_none());

        // Solid pure red (255, 0, 0) must encode as straight BGRA [0, 0, 255, 255].
        let solid_red = [255u8, 0, 0].repeat(4 * 4);
        let img = build_blurred_backdrop_image(4, 4, &solid_red, 0.0, 1.0).unwrap();
        assert_eq!(img.size(0), size(4.into(), 4.into()));
        let bytes = img.as_bytes(0).unwrap();
        for pixel in bytes.as_chunks::<4>().0 {
            assert_eq!(pixel, &[0, 0, 255, 255]);
        }

        // Step edge (left black, right white) must smooth across the boundary when blurred.
        let mut step = vec![0u8; 16 * 4 * 3];
        for y in 0..4 {
            for x in 8..16 {
                let idx = (y * 16 + x) * 3;
                step[idx] = 255;
                step[idx + 1] = 255;
                step[idx + 2] = 255;
            }
        }
        let blurred = build_blurred_backdrop_image(16, 4, &step, 18.0, 4.0).unwrap();
        let out = blurred.as_bytes(0).unwrap();
        let edge_left = out[(7) * 4];
        let edge_right = out[(8) * 4];
        assert!(edge_left > 10 && edge_left < 200, "edge_left={edge_left}");
        assert!(
            edge_right > 55 && edge_right < 245,
            "edge_right={edge_right}"
        );
        assert_eq!(out[(7) * 4 + 3], 255);
    }

    #[test]
    fn box_blur_radii_are_nonzero_and_monotonic() {
        let mut prev_var = 0usize;
        for step in 1..=48 {
            let sigma = step as f32 * 0.5;
            let radii = box_blur_radii_for_sigma(sigma);
            assert!(
                radii.iter().any(|&r| r > 0),
                "sigma={sigma} produced zero radii: {radii:?}"
            );
            let var_sum: usize = radii.iter().map(|&r| r * (r + 1)).sum();
            assert!(
                var_sum >= prev_var,
                "non-monotonic variance at sigma={sigma}: {var_sum} < {prev_var} ({radii:?})"
            );
            prev_var = var_sum;
        }
    }

    #[test]
    fn build_blurred_backdrop_image_padded_replicates_edges_without_drift() {
        let w = 8u32;
        let h = 6u32;
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h {
            for x in 0..w {
                rgb.push((x * 32) as u8);
                rgb.push((y * 42) as u8);
                rgb.push(((x + y) * 18) as u8);
            }
        }

        let unpadded = build_blurred_backdrop_image(w, h, &rgb, 16.0, 4.0).unwrap();
        let padded = build_blurred_backdrop_image_padded(w, h, &rgb, 16.0, 4.0).unwrap();
        let pw = (w + 2) as usize;
        let ph = (h + 2) as usize;
        assert_eq!(padded.size(0), size((pw as i32).into(), (ph as i32).into()));

        let u_bytes = unpadded.as_bytes(0).unwrap();
        let p_bytes = padded.as_bytes(0).unwrap();

        let get_px = |buf: &[u8], stride: usize, x: usize, y: usize| -> [u8; 4] {
            let i = (y * stride + x) * 4;
            [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
        };

        for y in 0..ph {
            for x in 0..pw {
                let sx = x.saturating_sub(1).min(w as usize - 1);
                let sy = y.saturating_sub(1).min(h as usize - 1);
                assert_eq!(
                    get_px(p_bytes, pw, x, y),
                    get_px(u_bytes, w as usize, sx, sy),
                    "mismatch at padded ({x}, {y}) -> src ({sx}, {sy})"
                );
                assert_eq!(get_px(p_bytes, pw, x, y)[3], 255);
            }
        }
    }

    #[test]
    fn acrylic_noise_image_is_cached_and_valid_bgra() {
        let a = acrylic_noise_image();
        let b = acrylic_noise_image();
        assert_eq!(a.id, b.id);
        assert_eq!(
            a.size(0),
            size(
                (NOISE_TEXTURE_SIZE as i32).into(),
                (NOISE_TEXTURE_SIZE as i32).into()
            )
        );
        let bytes = a.as_bytes(0).unwrap();
        assert_eq!(
            bytes.len(),
            (NOISE_TEXTURE_SIZE as usize) * (NOISE_TEXTURE_SIZE as usize) * 4
        );
        assert_eq!(bytes[0], bytes[1]);
        assert_eq!(bytes[1], bytes[2]);
        assert_eq!(bytes[3], 9);
    }

    #[gpui::test]
    fn window_backdrop_blur_map_isolates_windows_and_returns_replaced_images(
        cx: &mut gpui::TestAppContext,
    ) {
        let win_a = cx
            .open_window(size(px(320.0), px(240.0)), |_, _| gpui::Empty)
            .window_id();
        let win_b = cx
            .open_window(size(px(320.0), px(240.0)), |_, _| gpui::Empty)
            .window_id();

        let img1 = build_blurred_backdrop_image(4, 4, &[10u8; 4 * 4 * 3], 0.0, 1.0).unwrap();
        let img2 = build_blurred_backdrop_image(4, 4, &[200u8; 4 * 4 * 3], 0.0, 1.0).unwrap();
        let img1_id = img1.id;
        let img2_id = img2.id;

        let mut map = WindowBackdropBlurMap::default();
        let vp = Bounds::new(point(px(0.0), px(0.0)), size(px(320.0), px(240.0)));
        assert!(
            map.set_window_layer(
                win_a,
                BackdropBlurLayer {
                    image: Some(img1),
                    viewport_bounds: vp,
                    blur_radius: 24.0,
                },
            )
            .is_none()
        );
        assert!(
            map.set_window_layer(
                win_b,
                BackdropBlurLayer {
                    image: Some(Arc::clone(&img2)),
                    viewport_bounds: vp,
                    blur_radius: 16.0,
                },
            )
            .is_none()
        );

        assert_eq!(
            map.get_window_layer(win_a)
                .unwrap()
                .image
                .as_ref()
                .unwrap()
                .id,
            img1_id
        );
        assert_eq!(
            map.get_window_layer(win_b)
                .unwrap()
                .image
                .as_ref()
                .unwrap()
                .id,
            img2_id
        );

        let replaced = map
            .set_window_layer(
                win_a,
                BackdropBlurLayer {
                    image: Some(img2),
                    viewport_bounds: vp,
                    blur_radius: 32.0,
                },
            )
            .unwrap();
        assert_eq!(replaced.id, img1_id);

        let removed = map.remove_window_layer(win_b).unwrap();
        assert_eq!(removed.id, img2_id);
        assert!(map.get_window_layer(win_b).is_none());
    }

    #[test]
    fn box_blur_vertical_row_major_matches_naive_column_reference() {
        let w = 7usize;
        let h = 9usize;
        let mut src = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                src.push((x * 37 + y * 13) as f32);
                src.push((y * 29 + x * 5) as f32);
                src.push(((x * y) * 7) as f32);
            }
        }
        for radius in [1usize, 2, 4, 12] {
            let mut dst = vec![0.0f32; src.len()];
            box_blur_vertical(&src, &mut dst, w, h, radius);

            let win = (radius * 2 + 1) as f32;
            for y in 0..h {
                for x in 0..w {
                    for c in 0..3 {
                        let mut acc = 0.0f32;
                        for dy in -(radius as isize)..=(radius as isize) {
                            let sy = (y as isize + dy).clamp(0, (h - 1) as isize) as usize;
                            acc += src[(sy * w + x) * 3 + c];
                        }
                        let expected = acc / win;
                        let actual = dst[(y * w + x) * 3 + c];
                        assert!(
                            (actual - expected).abs() < 1e-3,
                            "mismatch r={radius} ({x},{y}) c={c}: actual={actual} expected={expected}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn build_vibrant_backdrop_image_padded_boosts_saturation_and_replicates_edges() {
        let w = 12u32;
        let h = 10u32;
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h {
            for x in 0..w {
                // Distinct muted blue-teal gradient to verify vibrancy boost and edge replication.
                rgb.push((40 + x * 4) as u8);
                rgb.push((70 + y * 6) as u8);
                rgb.push((120 + x * 3) as u8);
            }
        }

        let dark_img = build_vibrant_backdrop_image_padded(w, h, &rgb, 18.0, 2.0, false).unwrap();
        let light_img = build_vibrant_backdrop_image_padded(w, h, &rgb, 18.0, 2.0, true).unwrap();
        let plain_img = build_blurred_backdrop_image_padded(w, h, &rgb, 18.0, 2.0).unwrap();

        let pw = (w + 2) as usize;
        let ph = (h + 2) as usize;
        assert_eq!(
            dark_img.size(0),
            size((pw as i32).into(), (ph as i32).into())
        );
        assert_eq!(
            light_img.size(0),
            size((pw as i32).into(), (ph as i32).into())
        );

        let dark_bytes = dark_img.as_bytes(0).unwrap();
        let light_bytes = light_img.as_bytes(0).unwrap();
        let plain_bytes = plain_img.as_bytes(0).unwrap();

        // Alpha must be strictly opaque everywhere.
        for px_bgra in dark_bytes.as_chunks::<4>().0 {
            assert_eq!(px_bgra[3], 255);
        }
        for px_bgra in light_bytes.as_chunks::<4>().0 {
            assert_eq!(px_bgra[3], 255);
        }

        // Edge texels replicate nearest interior texel within ±1 LSB triangular dither.
        let get_px = |buf: &[u8], x: usize, y: usize| -> [i16; 3] {
            let i = (y * pw + x) * 4;
            [
                i16::from(buf[i]),
                i16::from(buf[i + 1]),
                i16::from(buf[i + 2]),
            ]
        };
        for x in 0..pw {
            let sx = x.clamp(1, w as usize);
            let top_edge = get_px(dark_bytes, x, 0);
            let top_int = get_px(dark_bytes, sx, 1);
            let bot_edge = get_px(dark_bytes, x, ph - 1);
            let bot_int = get_px(dark_bytes, sx, ph - 2);
            for c in 0..3 {
                assert_eq!(top_edge[c], top_int[c]);
                assert_eq!(bot_edge[c], bot_int[c]);
            }
        }

        // Dark vibrant center has stronger chroma spread (max - min) than plain blur.
        let ci = ((ph / 2) * pw + (pw / 2)) * 4;
        let chroma = |buf: &[u8]| -> i16 {
            let b = i16::from(buf[ci]);
            let g = i16::from(buf[ci + 1]);
            let r = i16::from(buf[ci + 2]);
            r.max(g).max(b) - r.min(g).min(b)
        };
        assert!(
            chroma(dark_bytes) > chroma(plain_bytes),
            "dark chroma {} should exceed plain chroma {}",
            chroma(dark_bytes),
            chroma(plain_bytes)
        );

        // Light mode lifts luminance higher than dark mode for identical input.
        let luma = |buf: &[u8]| -> f32 {
            0.0722 * f32::from(buf[ci])
                + 0.7152 * f32::from(buf[ci + 1])
                + 0.2126 * f32::from(buf[ci + 2])
        };
        assert!(luma(light_bytes) > luma(dark_bytes));
    }

    #[test]
    fn frosted_grain_image_is_cached_dedicated_size_and_low_alpha() {
        let df_a = frosted_grain_image(false, false);
        let df_b = frosted_grain_image(false, false);
        assert_eq!(df_a.id, df_b.id);
        assert_eq!(
            df_a.size(0),
            size(
                (FLOATING_GRAIN_WIDTH as i32).into(),
                (FLOATING_GRAIN_HEIGHT as i32).into()
            )
        );

        let dd = frosted_grain_image(false, true);
        let ld = frosted_grain_image(true, true);
        let lf = frosted_grain_image(true, false);
        assert_eq!(
            dd.size(0),
            size(
                (DOCKED_GRAIN_WIDTH as i32).into(),
                (DOCKED_GRAIN_HEIGHT as i32).into()
            )
        );
        assert_eq!(ld.size(0), dd.size(0));
        assert_eq!(lf.size(0), df_a.size(0));

        // Verify subtle alpha bounds and balanced positive/negative frosted micro-grain.
        for (img, max_alpha) in [(df_a, 8u8), (lf, 10u8), (dd, 5u8), (ld, 6u8)] {
            let bytes = img.as_bytes(0).unwrap();
            let mut pos_count = 0usize;
            let mut neg_count = 0usize;
            for px_bgra in bytes.as_chunks::<4>().0 {
                assert!(
                    px_bgra[3] <= max_alpha,
                    "alpha {} exceeded cap {max_alpha}",
                    px_bgra[3]
                );
                if px_bgra[2] == 255 {
                    pos_count += 1;
                } else {
                    neg_count += 1;
                }
            }
            assert!(pos_count > 0 && neg_count > 0);
        }
    }
}
