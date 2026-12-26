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
//!   `paint_image` path, then layer a pre-blended sRGB frosted tint gradient, compact `256×256`
//!   high-pass micro-grain texture (in [`BackdropQualityTier::Full`]), and at most one crisp
//!   non-blurred specular top catchlight.
//! - Docked panels skip both the workspace snapshot and micro-grain texture so OS DWM Acrylic /
//!   Mica / macOS Vibrancy shines through with minimal fragment overdraw, receiving only a
//!   razor-clean 1px top architectural catchlight in [`BackdropQualityTier::Full`].
//! - Card surfaces rely on crisp 1px container borders with zero inset SDF shadow passes.

use crate::tokens::ComponentTheme;
use gpui_kit::{
    App, Bounds, BoxShadow, ColorSpace, Corners, Edges, Element, ElementId, Global,
    GlobalElementId, Hsla, InspectorElementId, LayoutId, Pixels, Position, RenderImage, Style,
    Window, fill, linear_color_stop, linear_gradient, point, px, rgba, size,
};
use image::{Frame, RgbaImage};
use pawsh_motion::{MotionPolicy, MotionPreset};
use smallvec::smallvec;
use std::collections::HashMap;
use std::panic::Location;
use std::sync::{Arc, OnceLock};

const NOISE_TEXTURE_SIZE: u32 = 256;

// Compact 256×256 seamless high-pass frosted micro-grain texture (256 KiB total VRAM,
// 2×2 exact periodic tiling of the 128×128 blue-noise kernel; ~43× less VRAM than legacy
// 1024×768 / 1024×512 multi-variant bitmaps).
const GRAIN_KERNEL_SIZE: usize = 128;
const FROSTED_GRAIN_SIZE: u32 = 256;

/// Hardware-aware quality tier governing OS backdrop effects, in-app CPU blur, micro-grain,
/// and elevation shadow budgets across `Ultra`/`Balanced`, reduced, and low-end/HC profiles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BackdropQualityTier {
    /// Full glass fidelity (`Ultra` / `Balanced` with animated shadows enabled and `!high_contrast`).
    #[default]
    Full,
    /// Lightweight translucent tier for reduced-effects profiles (no grain, 0 inset shadows,
    /// max 1 outer shadow `<= 16px` blur).
    BalancedLite,
    /// Flat solid/translucent tier with zero CPU blur, zero grain, and zero inset/outer shadows
    /// (`LowEnd` / `Minimal` / `Off` / OS reduced motion / High Contrast).
    Flat,
}

impl BackdropQualityTier {
    /// Resolves the active backdrop quality tier from `policy` and `high_contrast`.
    ///
    /// - `high_contrast`, `!policy.enabled`, `policy.effective_reduced_motion`, or
    ///   `LowEnd`/`Minimal`/`Off` presets => [`Self::Flat`].
    /// - `Ultra`/`Balanced` with `animated_shadows == false` (custom reduced GPU profile) =>
    ///   [`Self::BalancedLite`].
    /// - `Ultra`/`Balanced` with full effects enabled => [`Self::Full`].
    #[inline]
    #[must_use]
    pub fn from_policy(policy: &MotionPolicy, high_contrast: bool) -> Self {
        if high_contrast || !policy.enabled || policy.effective_reduced_motion {
            return Self::Flat;
        }
        match policy.preset {
            MotionPreset::LowEnd | MotionPreset::Minimal | MotionPreset::Off => Self::Flat,
            MotionPreset::Ultra | MotionPreset::Balanced => {
                if policy.allows_animated_shadows() {
                    Self::Full
                } else {
                    Self::BalancedLite
                }
            }
        }
    }
}

/// Inspectable per-surface draw budget produced by [`AcrylicBackdrop::paint_plan`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AcrylicPaintPlan {
    pub paints_blur_image: bool,
    pub paints_gradient: bool,
    pub paints_solid_fill: bool,
    pub uses_oklab: bool,
    pub paints_grain: bool,
    pub inset_shadow_count: usize,
    pub paints_top_rim: bool,
}

/// Converts a finite non-negative `f32` channel value into `u8`, clamping to `0.0..=255.0`.
#[inline]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "value is explicitly clamped to the u8 range 0.0..=255.0"
)]
fn f32_to_u8_clamped(v: f32) -> u8 {
    v.clamp(0.0, 255.0) as u8
}

/// Converts a finite non-negative `f32` index or kernel width into `usize` by truncation.
#[inline]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "callers pass finite non-negative indices or small clamped counts"
)]
fn f32_to_usize_nonneg(v: f32) -> usize {
    v.max(0.0) as usize
}

/// Cached downsampled blurred workspace snapshot for a single GPUI window.
#[derive(Clone, Debug)]
pub struct BackdropBlurLayer {
    pub image: Option<Arc<RenderImage>>,
    pub viewport_bounds: Bounds<Pixels>,
    pub blur_radius: f32,
}

/// Multi-window global registry mapping [`gpui_kit::WindowId`] to its current blurred workspace layer.
#[derive(Default)]
pub struct WindowBackdropBlurMap {
    layers: HashMap<gpui_kit::WindowId, BackdropBlurLayer>,
}

impl Global for WindowBackdropBlurMap {}

impl WindowBackdropBlurMap {
    /// Installs or replaces the blurred backdrop layer for `window_id`, returning the superseded
    /// [`RenderImage`] (if any) so the caller can release it with `window.drop_image(...)`.
    pub fn set_window_layer(
        &mut self,
        window_id: gpui_kit::WindowId,
        layer: BackdropBlurLayer,
    ) -> Option<Arc<RenderImage>> {
        self.layers
            .insert(window_id, layer)
            .and_then(|prev| prev.image)
    }

    /// Removes and returns the blurred backdrop image associated with `window_id`.
    pub fn remove_window_layer(
        &mut self,
        window_id: gpui_kit::WindowId,
    ) -> Option<Arc<RenderImage>> {
        self.layers.remove(&window_id).and_then(|prev| prev.image)
    }

    /// Reads the blurred backdrop layer for `window_id`.
    #[must_use]
    pub fn get_window_layer(&self, window_id: gpui_kit::WindowId) -> Option<&BackdropBlurLayer> {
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
    let mut wl = f32_to_usize_nonneg(w_ideal.floor());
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
    let m = f32_to_usize_nonneg(m_ideal.round().clamp(0.0, max_m));
    [
        if 0 < m { r_lo } else { r_hi },
        if 1 < m { r_lo } else { r_hi },
        if 2 < m { r_lo } else { r_hi },
    ]
}

/// Compile-time exact gamma-2.0 sRGB `u8` -> linear `[0.0, 1.0]` LUT (zero runtime init).
const SRGB_TO_LINEAR_LUT: [f32; 256] = {
    let mut lut = [0.0f32; 256];
    let mut i = 0usize;
    while i < 256 {
        let norm = i as f32 / 255.0;
        lut[i] = norm * norm;
        i += 1;
    }
    lut
};

/// Compile-time exact `u8` -> `[0.0, 1.0]` LUT for passthrough vibrancy conversion.
const SRGB_UNIT_LUT: [f32; 256] = {
    let mut lut = [0.0f32; 256];
    let mut i = 0usize;
    while i < 256 {
        lut[i] = i as f32 / 255.0;
        i += 1;
    }
    lut
};

/// Hardware-accelerated exact conversion from linear light `[0.0, 1.0]` to gamma-2.0 sRGB `[0.0, 1.0]`.
///
/// Compiles to branchless `maxss` + `minss` + `sqrtss` / SIMD `vsqrtps` without LUT cache gathers.
#[inline]
fn linear_to_srgb_unit(v: f32) -> f32 {
    if v > 0.0 {
        v.min(1.0).sqrt()
    } else {
        0.0
    }
}

/// Fills a packed RGB8 byte slice (`len` truncated to a multiple of 3) with a constant RGB color.
///
/// Uses a pure `memset` path for grayscale colors and doubling `copy_within` for wide chromatic
/// spans to eliminate per-pixel bounds checks.
#[inline]
pub fn fill_rgb_span(dst: &mut [u8], color: [u8; 3]) {
    let len = dst.len() - (dst.len() % 3);
    if len == 0 {
        return;
    }
    let dst = &mut dst[..len];
    if color[0] == color[1] && color[1] == color[2] {
        dst.fill(color[0]);
        return;
    }

    // Seed up to 16 pixels (48 bytes) via chunked writes, then double via `copy_within` (`memcpy`).
    let seed_len = len.min(48);
    for px_rgb in dst[..seed_len].as_chunks_mut::<3>().0 {
        *px_rgb = color;
    }
    let mut filled = seed_len;
    while filled < len {
        let copy_len = filled.min(len - filled);
        dst.copy_within(0..copy_len, filled);
        filled += copy_len;
    }
}

/// Fills an axis-aligned rectangle `[x0..x1, y0..y1)` inside a packed RGB8 buffer using a single
/// filled span on the top row copied across remaining rows via `copy_within`.
#[allow(
    clippy::too_many_arguments,
    reason = "explicit rectangle bounds and buffer dimensions avoid intermediate struct allocation in hot fill path"
)]
#[inline]
pub fn fill_rgb_rect(
    rgb: &mut [u8],
    width: usize,
    height: usize,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    color: [u8; 3],
) {
    let x1 = x1.min(width);
    let y1 = y1.min(height);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let row_stride = width * 3;
    let span_start = x0 * 3;
    let span_end = x1 * 3;
    let first_start = y0 * row_stride + span_start;
    let first_end = y0 * row_stride + span_end;
    if first_end > rgb.len() {
        return;
    }

    fill_rgb_span(&mut rgb[first_start..first_end], color);
    for y in (y0 + 1)..y1 {
        let dst_start = y * row_stride + span_start;
        if dst_start + (span_end - span_start) > rgb.len() {
            break;
        }
        rgb.copy_within(first_start..first_end, dst_start);
    }
}

/// Fills an axis-aligned vertical gradient `[x0..x1, y0..y1)` inside a packed RGB8 buffer,
/// interpolating once per row and filling each horizontal span with [`fill_rgb_span`].
#[allow(
    clippy::too_many_arguments,
    reason = "explicit rectangle bounds, buffer dimensions, and gradient endpoints avoid intermediate struct allocation"
)]
#[inline]
pub fn fill_rgb_vertical_gradient(
    rgb: &mut [u8],
    width: usize,
    height: usize,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    top: [u8; 3],
    bot: [u8; 3],
) {
    let x1 = x1.min(width);
    let y1 = y1.min(height);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    if top == bot {
        fill_rgb_rect(rgb, width, height, x0, y0, x1, y1, top);
        return;
    }
    let row_stride = width * 3;
    let span_start = x0 * 3;
    let span_end = x1 * 3;
    let span_rows = (y1 - y0).saturating_sub(1);
    let inv_span = if span_rows == 0 {
        0.0
    } else {
        1.0 / span_rows as f32
    };
    let top_f = [f32::from(top[0]), f32::from(top[1]), f32::from(top[2])];
    let delta_f = [
        f32::from(bot[0]) - top_f[0],
        f32::from(bot[1]) - top_f[1],
        f32::from(bot[2]) - top_f[2],
    ];

    for y in y0..y1 {
        let dst_start = y * row_stride + span_start;
        let dst_end = y * row_stride + span_end;
        if dst_end > rgb.len() {
            break;
        }
        let t = (y - y0) as f32 * inv_span;
        let color = [
            f32_to_u8_clamped(top_f[0] + delta_f[0] * t + 0.5),
            f32_to_u8_clamped(top_f[1] + delta_f[1] * t + 0.5),
            f32_to_u8_clamped(top_f[2] + delta_f[2] * t + 0.5),
        ];
        fill_rgb_span(&mut rgb[dst_start..dst_end], color);
    }
}

/// Internal reusable working buffers owned by [`AcrylicBlurScratch`].
#[derive(Clone, Debug, Default)]
struct BlurWorkBuffers {
    linear_a: Vec<f32>,
    linear_b: Vec<f32>,
    halo: Vec<f32>,
    vertical_sums: Vec<f32>,
    halo_x_lut: Vec<(u32, u32, f32)>,
}

impl BlurWorkBuffers {
    fn clear(&mut self) {
        self.linear_a = Vec::new();
        self.linear_b = Vec::new();
        self.halo = Vec::new();
        self.vertical_sums = Vec::new();
        self.halo_x_lut = Vec::new();
    }

    /// Runs the linear-light dual-scale Gaussian box blur over `rgb_pixels` into `self.linear_a`,
    /// leaving values in linear light `[0.0, 1.0]`. Returns `Some((w, h))` on success.
    fn blur_rgb_linear_into(
        &mut self,
        width: u32,
        height: u32,
        rgb_pixels: &[u8],
        blur_radius_px: f32,
        downscale_factor: f32,
    ) -> Option<(usize, usize)> {
        if width < 2 || height < 2 {
            return None;
        }
        let w = width as usize;
        let h = height as usize;
        let expected_len = w.checked_mul(h)?.checked_mul(3)?;
        if rgb_pixels.len() != expected_len {
            return None;
        }

        // Convert sRGB u8 -> linear light via compile-time 256-entry LUT into reused buffer
        // without per-element push/capacity checks.
        if self.linear_a.len() != expected_len {
            self.linear_a.resize(expected_len, 0.0);
        }
        for (dst, &ch) in self.linear_a[..expected_len].iter_mut().zip(rgb_pixels) {
            *dst = SRGB_TO_LINEAR_LUT[usize::from(ch)];
        }

        if self.linear_b.len() < expected_len {
            self.linear_b.resize(expected_len, 0.0);
        }
        let scratch = &mut self.linear_b[..expected_len];

        let scale = if downscale_factor.is_finite() && downscale_factor > 1.0 {
            downscale_factor
        } else {
            1.0
        };
        let sigma = (blur_radius_px / scale) * 0.92;
        for radius in box_blur_radii_for_sigma(sigma) {
            if radius > 0 {
                box_blur_horizontal(&self.linear_a, scratch, w, h, radius);
                box_blur_vertical(
                    scratch,
                    &mut self.linear_a,
                    w,
                    h,
                    radius,
                    &mut self.vertical_sums,
                );
            }
        }

        // Dual-scale subsurface scatter halo for creamy optical falloff on real frosted glass.
        // Reuses `self.linear_b[..halo_len]` as the halo scratch buffer (zero extra allocation).
        if sigma >= 1.5 && w >= 8 && h >= 8 {
            let (hw, hh) = downsample_2x_rgb_into(&self.linear_a, w, h, &mut self.halo);
            let halo_len = hw * hh * 3;
            let wide_scratch = &mut self.linear_b[..halo_len];
            let wide_sigma = (sigma * 1.15).clamp(1.0, 24.0);
            let wide_radii = box_blur_radii_for_sigma(wide_sigma);
            for &radius in &wide_radii[..2] {
                if radius > 0 {
                    box_blur_horizontal(&self.halo, wide_scratch, hw, hh, radius);
                    box_blur_vertical(
                        wide_scratch,
                        &mut self.halo,
                        hw,
                        hh,
                        radius,
                        &mut self.vertical_sums,
                    );
                }
            }
            blend_upsampled_halo(
                &mut self.linear_a,
                &self.halo,
                w,
                h,
                hw,
                hh,
                &mut self.halo_x_lut,
            );
        }

        Some((w, h))
    }
}

/// Reusable scratch buffer pool for in-app acrylic backdrop rasterization and dual-scale
/// Gaussian blur, avoiding ~8–9 MiB of per-rebuild heap allocations across consecutive frames.
#[derive(Clone, Debug, Default)]
pub struct AcrylicBlurScratch {
    width: u32,
    height: u32,
    rgb: Vec<u8>,
    work: BlurWorkBuffers,
    bgra: Vec<u8>,
}

impl AcrylicBlurScratch {
    /// Creates an empty scratch pool; buffers allocate lazily on first use and stay retained.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Resizes the internal packed RGB8 rasterization buffer to `width × height × 3` (reusing
    /// existing capacity without reallocating) and returns a mutable slice for painting.
    ///
    /// Returns `None` if `width < 2`, `height < 2`, or dimensions overflow.
    pub fn prepare_rgb(&mut self, width: u32, height: u32) -> Option<&mut [u8]> {
        if width < 2 || height < 2 {
            return None;
        }
        let len = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(3)?;
        self.width = width;
        self.height = height;
        self.rgb.resize(len, 0);
        Some(&mut self.rgb)
    }

    /// Returns the dimensions last configured via [`Self::prepare_rgb`].
    #[must_use]
    pub const fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Immutable view of the internal packed RGB8 buffer populated via [`Self::prepare_rgb`].
    #[must_use]
    pub fn rgb_buffer(&self) -> &[u8] {
        &self.rgb
    }

    /// Mutable view of the internal packed RGB8 buffer populated via [`Self::prepare_rgb`].
    pub fn rgb_buffer_mut(&mut self) -> &mut [u8] {
        &mut self.rgb
    }

    /// Fills a horizontal RGB8 span `[x0..x1)` on row `y` of the internal RGB buffer.
    #[inline]
    pub fn fill_rgb_span(&mut self, y: usize, x0: usize, x1: usize, color: [u8; 3]) {
        let w = self.width as usize;
        let h = self.height as usize;
        let x1 = x1.min(w);
        if y >= h || x1 <= x0 {
            return;
        }
        let row_start = y * w * 3;
        let start = row_start + x0 * 3;
        let end = row_start + x1 * 3;
        if end <= self.rgb.len() {
            fill_rgb_span(&mut self.rgb[start..end], color);
        }
    }

    /// Fills a rectangle `[x0..x1, y0..y1)` inside the internal RGB buffer.
    #[inline]
    pub fn fill_rgb_rect(&mut self, x0: usize, y0: usize, x1: usize, y1: usize, color: [u8; 3]) {
        fill_rgb_rect(
            &mut self.rgb,
            self.width as usize,
            self.height as usize,
            x0,
            y0,
            x1,
            y1,
            color,
        );
    }

    /// Fills a vertical gradient `[x0..x1, y0..y1)` inside the internal RGB buffer.
    #[inline]
    pub fn fill_rgb_vertical_gradient(
        &mut self,
        x0: usize,
        y0: usize,
        x1: usize,
        y1: usize,
        top: [u8; 3],
        bot: [u8; 3],
    ) {
        fill_rgb_vertical_gradient(
            &mut self.rgb,
            self.width as usize,
            self.height as usize,
            x0,
            y0,
            x1,
            y1,
            top,
            bot,
        );
    }

    /// Releases all retained heap allocations (e.g. when acrylic blur mode is turned off).
    pub fn clear_buffers(&mut self) {
        self.width = 0;
        self.height = 0;
        self.rgb = Vec::new();
        self.work.clear();
        self.bgra = Vec::new();
    }

    /// Rebuilds an unpadded straight-alpha BGRA8 [`RenderImage`] using this scratch pool.
    #[must_use]
    pub fn build_blurred_backdrop_image(
        &mut self,
        width: u32,
        height: u32,
        rgb_pixels: &[u8],
        blur_radius_px: f32,
        downscale_factor: f32,
    ) -> Option<Arc<RenderImage>> {
        let (w, h) = validate_rgb_dims(width, height, rgb_pixels)?;
        let mut bgra = vec![0u8; w.checked_mul(h)?.checked_mul(4)?];
        if !blur_radius_px.is_finite() || blur_radius_px <= 0.5 {
            pack_rgb_passthrough_to_bgra(rgb_pixels, &mut bgra);
        } else {
            self.work.blur_rgb_linear_into(
                width,
                height,
                rgb_pixels,
                blur_radius_px,
                downscale_factor,
            )?;
            pack_linear_to_bgra(&self.work.linear_a, &mut bgra);
        }
        let rgba_buf = RgbaImage::from_raw(width, height, bgra)?;
        Some(Arc::new(RenderImage::new(smallvec![Frame::new(rgba_buf)])))
    }

    /// Rebuilds a `(width + 2) × (height + 2)` edge-replicated straight-BGRA8 [`RenderImage`]
    /// using this scratch pool.
    #[must_use]
    pub fn build_blurred_backdrop_image_padded(
        &mut self,
        width: u32,
        height: u32,
        rgb_pixels: &[u8],
        blur_radius_px: f32,
        downscale_factor: f32,
    ) -> Option<Arc<RenderImage>> {
        let (w, h) = validate_rgb_dims(width, height, rgb_pixels)?;
        let padded_w = width.checked_add(2)?;
        let padded_h = height.checked_add(2)?;
        let out_len = (padded_w as usize)
            .checked_mul(padded_h as usize)?
            .checked_mul(4)?;
        let mut bgra = vec![0u8; out_len];

        if !blur_radius_px.is_finite() || blur_radius_px <= 0.5 {
            pack_rgb_passthrough_to_bgra_padded(rgb_pixels, w, h, &mut bgra);
        } else {
            self.work.blur_rgb_linear_into(
                width,
                height,
                rgb_pixels,
                blur_radius_px,
                downscale_factor,
            )?;
            pack_linear_to_bgra_padded(&self.work.linear_a, w, h, &mut bgra);
        }

        let rgba_buf = RgbaImage::from_raw(padded_w, padded_h, bgra)?;
        Some(Arc::new(RenderImage::new(smallvec![Frame::new(rgba_buf)])))
    }

    /// Rebuilds a `(width + 2) × (height + 2)` vibrancy-equalized straight-BGRA8 [`RenderImage`]
    /// from an external RGB8 slice using this scratch pool.
    #[must_use]
    pub fn build_vibrant_backdrop_image_padded(
        &mut self,
        width: u32,
        height: u32,
        rgb_pixels: &[u8],
        blur_radius_px: f32,
        downscale_factor: f32,
        is_light: bool,
    ) -> Option<Arc<RenderImage>> {
        let (w, h) = validate_rgb_dims(width, height, rgb_pixels)?;
        let padded_w = width.checked_add(2)?;
        let padded_h = height.checked_add(2)?;
        let out_len = (padded_w as usize)
            .checked_mul(padded_h as usize)?
            .checked_mul(4)?;
        let mut bgra = vec![0u8; out_len];

        if !blur_radius_px.is_finite() || blur_radius_px <= 0.5 {
            pack_rgb_vibrant_passthrough_to_bgra_padded(rgb_pixels, w, h, is_light, &mut bgra);
        } else {
            self.work.blur_rgb_linear_into(
                width,
                height,
                rgb_pixels,
                blur_radius_px,
                downscale_factor,
            )?;
            pack_linear_vibrant_to_bgra_padded(&self.work.linear_a, w, h, is_light, &mut bgra);
        }

        let rgba_buf = RgbaImage::from_raw(padded_w, padded_h, bgra)?;
        Some(Arc::new(RenderImage::new(smallvec![Frame::new(rgba_buf)])))
    }

    /// Rebuilds a `(width + 2) × (height + 2)` edge-replicated straight-BGRA8 [`RenderImage`]
    /// directly from the internal RGB8 buffer prepared via [`Self::prepare_rgb`].
    #[must_use]
    pub fn build_blurred_from_rgb_padded(
        &mut self,
        blur_radius_px: f32,
        downscale_factor: f32,
    ) -> Option<Arc<RenderImage>> {
        let (w, h) = validate_rgb_dims(self.width, self.height, &self.rgb)?;
        let padded_w = self.width.checked_add(2)?;
        let padded_h = self.height.checked_add(2)?;
        let out_len = (padded_w as usize)
            .checked_mul(padded_h as usize)?
            .checked_mul(4)?;
        let mut bgra = vec![0u8; out_len];

        if !blur_radius_px.is_finite() || blur_radius_px <= 0.5 {
            pack_rgb_passthrough_to_bgra_padded(&self.rgb, w, h, &mut bgra);
        } else {
            self.work.blur_rgb_linear_into(
                self.width,
                self.height,
                &self.rgb,
                blur_radius_px,
                downscale_factor,
            )?;
            pack_linear_to_bgra_padded(&self.work.linear_a, w, h, &mut bgra);
        }

        let rgba_buf = RgbaImage::from_raw(padded_w, padded_h, bgra)?;
        Some(Arc::new(RenderImage::new(smallvec![Frame::new(rgba_buf)])))
    }

    /// Rebuilds a `(width + 2) × (height + 2)` vibrancy-equalized straight-BGRA8 [`RenderImage`]
    /// directly from the internal RGB8 buffer prepared via [`Self::prepare_rgb`].
    #[must_use]
    pub fn build_vibrant_from_rgb_padded(
        &mut self,
        blur_radius_px: f32,
        downscale_factor: f32,
        is_light: bool,
    ) -> Option<Arc<RenderImage>> {
        let (w, h) = validate_rgb_dims(self.width, self.height, &self.rgb)?;
        let padded_w = self.width.checked_add(2)?;
        let padded_h = self.height.checked_add(2)?;
        let out_len = (padded_w as usize)
            .checked_mul(padded_h as usize)?
            .checked_mul(4)?;
        let mut bgra = vec![0u8; out_len];

        if !blur_radius_px.is_finite() || blur_radius_px <= 0.5 {
            pack_rgb_vibrant_passthrough_to_bgra_padded(&self.rgb, w, h, is_light, &mut bgra);
        } else {
            self.work.blur_rgb_linear_into(
                self.width,
                self.height,
                &self.rgb,
                blur_radius_px,
                downscale_factor,
            )?;
            pack_linear_vibrant_to_bgra_padded(&self.work.linear_a, w, h, is_light, &mut bgra);
        }

        let rgba_buf = RgbaImage::from_raw(padded_w, padded_h, bgra)?;
        Some(Arc::new(RenderImage::new(smallvec![Frame::new(rgba_buf)])))
    }

    /// Renders a `(width + 2) × (height + 2)` vibrancy-equalized straight-BGRA8 buffer into the
    /// retained internal `bgra` scratch `Vec<u8>` with zero heap allocations in steady state.
    #[must_use]
    pub fn build_vibrant_bgra_padded(
        &mut self,
        width: u32,
        height: u32,
        rgb_pixels: &[u8],
        blur_radius_px: f32,
        downscale_factor: f32,
        is_light: bool,
    ) -> Option<&[u8]> {
        let (w, h) = validate_rgb_dims(width, height, rgb_pixels)?;
        let padded_w = width.checked_add(2)?;
        let padded_h = height.checked_add(2)?;
        let out_len = (padded_w as usize)
            .checked_mul(padded_h as usize)?
            .checked_mul(4)?;
        self.bgra.resize(out_len, 0);

        if !blur_radius_px.is_finite() || blur_radius_px <= 0.5 {
            pack_rgb_vibrant_passthrough_to_bgra_padded(rgb_pixels, w, h, is_light, &mut self.bgra);
        } else {
            self.work.blur_rgb_linear_into(
                width,
                height,
                rgb_pixels,
                blur_radius_px,
                downscale_factor,
            )?;
            pack_linear_vibrant_to_bgra_padded(&self.work.linear_a, w, h, is_light, &mut self.bgra);
        }

        Some(&self.bgra)
    }
}

#[inline]
fn validate_rgb_dims(width: u32, height: u32, rgb_pixels: &[u8]) -> Option<(usize, usize)> {
    if width < 2 || height < 2 {
        return None;
    }
    let w = width as usize;
    let h = height as usize;
    let expected_len = w.checked_mul(h)?.checked_mul(3)?;
    if rgb_pixels.len() != expected_len {
        return None;
    }
    Some((w, h))
}

fn downsample_2x_rgb_into(src: &[f32], w: usize, h: usize, dst: &mut Vec<f32>) -> (usize, usize) {
    let hw = (w / 2).max(1);
    let hh = (h / 2).max(1);
    let out_len = hw * hh * 3;
    if dst.len() != out_len {
        dst.resize(out_len, 0.0);
    }
    let row_stride = w * 3;
    let out_stride = hw * 3;
    let even_width = w >= 2 && w == hw * 2;
    for hy in 0..hh {
        let sy0 = (hy * 2).min(h - 1);
        let sy1 = (sy0 + 1).min(h - 1);
        let r0 = &src[sy0 * row_stride..(sy0 + 1) * row_stride];
        let r1 = &src[sy1 * row_stride..(sy1 + 1) * row_stride];
        let out_row = &mut dst[hy * out_stride..(hy + 1) * out_stride];
        if even_width {
            for ((out_px, p0), p1) in out_row
                .as_chunks_mut::<3>()
                .0
                .iter_mut()
                .zip(r0.as_chunks::<6>().0)
                .zip(r1.as_chunks::<6>().0)
            {
                out_px[0] = (p0[0] + p0[3] + p1[0] + p1[3]) * 0.25;
                out_px[1] = (p0[1] + p0[4] + p1[1] + p1[4]) * 0.25;
                out_px[2] = (p0[2] + p0[5] + p1[2] + p1[5]) * 0.25;
            }
        } else {
            for (hx, out_px) in out_row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let sx0 = (hx * 2).min(w - 1);
                let sx1 = (sx0 + 1).min(w - 1);
                let i0 = sx0 * 3;
                let i1 = sx1 * 3;
                out_px[0] = (r0[i0] + r0[i1] + r1[i0] + r1[i1]) * 0.25;
                out_px[1] = (r0[i0 + 1] + r0[i1 + 1] + r1[i0 + 1] + r1[i1 + 1]) * 0.25;
                out_px[2] = (r0[i0 + 2] + r0[i1 + 2] + r1[i0 + 2] + r1[i1 + 2]) * 0.25;
            }
        }
    }
    (hw, hh)
}

fn blend_upsampled_halo(
    primary: &mut [f32],
    halo: &[f32],
    w: usize,
    h: usize,
    hw: usize,
    hh: usize,
    x_lut: &mut Vec<(u32, u32, f32)>,
) {
    const HALO_WEIGHT: f32 = 0.22;
    const PRIMARY_WEIGHT: f32 = 1.0 - HALO_WEIGHT;
    let max_hx = (hw - 1) as f32;
    let max_hy = (hh - 1) as f32;
    let scale_x = hw as f32 / w as f32;
    let scale_y = hh as f32 / h as f32;

    // Precompute per-column bilinear tap indices and horizontal fraction once per rebuild.
    x_lut.clear();
    x_lut.reserve(w);
    for x in 0..w {
        let fx = ((x as f32 + 0.5) * scale_x - 0.5).clamp(0.0, max_hx);
        let x0 = f32_to_usize_nonneg(fx.floor());
        let x1 = (x0 + 1).min(hw - 1);
        let tx = fx - x0 as f32;
        x_lut.push((
            u32::try_from(x0 * 3).unwrap_or(u32::MAX),
            u32::try_from(x1 * 3).unwrap_or(u32::MAX),
            tx,
        ));
    }

    let halo_stride = hw * 3;
    let dst_stride = w * 3;
    for y in 0..h {
        let fy = ((y as f32 + 0.5) * scale_y - 0.5).clamp(0.0, max_hy);
        let y0 = f32_to_usize_nonneg(fy.floor());
        let y1 = (y0 + 1).min(hh - 1);
        let ty = fy - y0 as f32;
        let inv_ty = 1.0 - ty;
        let row0 = &halo[y0 * halo_stride..(y0 + 1) * halo_stride];
        let row1 = &halo[y1 * halo_stride..(y1 + 1) * halo_stride];
        let dst_row = &mut primary[y * dst_stride..(y + 1) * dst_stride];

        for (dst_px, &(i0_u32, i1_u32, tx)) in
            dst_row.as_chunks_mut::<3>().0.iter_mut().zip(x_lut.iter())
        {
            let i0 = i0_u32 as usize;
            let i1 = i1_u32 as usize;
            let inv_tx = 1.0 - tx;
            let w00 = inv_tx * inv_ty;
            let w01 = tx * inv_ty;
            let w10 = inv_tx * ty;
            let w11 = tx * ty;

            for c in 0..3 {
                let sample = row0[i0 + c] * w00
                    + row0[i1 + c] * w01
                    + row1[i0 + c] * w10
                    + row1[i1 + c] * w11;
                dst_px[c] = dst_px[c] * PRIMARY_WEIGHT + sample * HALO_WEIGHT;
            }
        }
    }
}

#[inline]
fn replicate_padded_row_borders(bgra: &mut [u8], padded_w: usize, h: usize) {
    let row_bytes = padded_w * 4;
    // Top border row 0 <- row 1.
    bgra.copy_within(row_bytes..(row_bytes * 2), 0);
    // Bottom border row (h + 1) <- row h.
    let last_interior = h * row_bytes;
    let bottom_row = (h + 1) * row_bytes;
    bgra.copy_within(last_interior..(last_interior + row_bytes), bottom_row);
}

fn pack_rgb_passthrough_to_bgra(rgb: &[u8], bgra: &mut [u8]) {
    for (src_px, dst_px) in rgb
        .as_chunks::<3>()
        .0
        .iter()
        .zip(bgra.as_chunks_mut::<4>().0.iter_mut())
    {
        *dst_px = [src_px[2], src_px[1], src_px[0], 255];
    }
}

fn pack_linear_to_bgra(linear: &[f32], bgra: &mut [u8]) {
    for (src_px, dst_px) in linear
        .as_chunks::<3>()
        .0
        .iter()
        .zip(bgra.as_chunks_mut::<4>().0.iter_mut())
    {
        let r = f32_to_u8_clamped(linear_to_srgb_unit(src_px[0]) * 255.0 + 0.5);
        let g = f32_to_u8_clamped(linear_to_srgb_unit(src_px[1]) * 255.0 + 0.5);
        let b = f32_to_u8_clamped(linear_to_srgb_unit(src_px[2]) * 255.0 + 0.5);
        *dst_px = [b, g, r, 255];
    }
}

fn pack_rgb_passthrough_to_bgra_padded(rgb: &[u8], w: usize, h: usize, bgra: &mut [u8]) {
    let padded_w = w + 2;
    let src_stride = w * 3;
    let dst_stride = padded_w * 4;
    for y in 0..h {
        let src_row = &rgb[y * src_stride..(y + 1) * src_stride];
        let dst_row = &mut bgra[(y + 1) * dst_stride..(y + 2) * dst_stride];
        let dst_pixels = dst_row.as_chunks_mut::<4>().0;
        for (src_px, dst_px) in src_row
            .as_chunks::<3>()
            .0
            .iter()
            .zip(dst_pixels[1..=w].iter_mut())
        {
            *dst_px = [src_px[2], src_px[1], src_px[0], 255];
        }
        dst_pixels[0] = dst_pixels[1];
        dst_pixels[w + 1] = dst_pixels[w];
    }
    replicate_padded_row_borders(bgra, padded_w, h);
}

fn pack_linear_to_bgra_padded(linear: &[f32], w: usize, h: usize, bgra: &mut [u8]) {
    let padded_w = w + 2;
    let src_stride = w * 3;
    let dst_stride = padded_w * 4;
    for y in 0..h {
        let src_row = &linear[y * src_stride..(y + 1) * src_stride];
        let dst_row = &mut bgra[(y + 1) * dst_stride..(y + 2) * dst_stride];
        let dst_pixels = dst_row.as_chunks_mut::<4>().0;
        for (src_px, dst_px) in src_row
            .as_chunks::<3>()
            .0
            .iter()
            .zip(dst_pixels[1..=w].iter_mut())
        {
            let r = f32_to_u8_clamped(linear_to_srgb_unit(src_px[0]) * 255.0 + 0.5);
            let g = f32_to_u8_clamped(linear_to_srgb_unit(src_px[1]) * 255.0 + 0.5);
            let b = f32_to_u8_clamped(linear_to_srgb_unit(src_px[2]) * 255.0 + 0.5);
            *dst_px = [b, g, r, 255];
        }
        dst_pixels[0] = dst_pixels[1];
        dst_pixels[w + 1] = dst_pixels[w];
    }
    replicate_padded_row_borders(bgra, padded_w, h);
}

/// Fast non-negative fractional part avoiding libm `floorf` calls on hot pixel loops.
#[inline]
fn fast_fract_nonneg(v: f32) -> f32 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "callers pass small non-negative pixel-coordinate hash inputs"
    )]
    let whole = v as u32;
    v - whole as f32
}

/// Fused vibrancy saturation boost, additive luminance equalization, and triangular anti-banding
/// dither directly into a straight-BGRA8 pixel (`SAT` / luminance bounds hoisted by const generic).
#[inline]
fn vibrant_srgb_to_bgra_pixel<const LIGHT: bool>(r: f32, g: f32, b: f32, dither: f32) -> [u8; 4] {
    let sat = if LIGHT { 1.24 } else { 1.42 };
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let r = (y + (r - y) * sat).clamp(0.0, 1.0);
    let g = (y + (g - y) * sat).clamp(0.0, 1.0);
    let b = (y + (b - y) * sat).clamp(0.0, 1.0);

    let target_y = if LIGHT {
        (0.14 + 0.86 * y).clamp(0.14, 1.0)
    } else {
        (0.032 + 0.84 * y).clamp(0.0, 0.88)
    };
    let delta = target_y - y;
    let bias = dither + 0.5;
    let out_r = f32_to_u8_clamped((r + delta).clamp(0.0, 1.0) * 255.0 + bias);
    let out_g = f32_to_u8_clamped((g + delta).clamp(0.0, 1.0) * 255.0 + bias);
    let out_b = f32_to_u8_clamped((b + delta).clamp(0.0, 1.0) * 255.0 + bias);
    [out_b, out_g, out_r, 255]
}

fn pack_linear_vibrant_to_bgra_padded_inner<const LIGHT: bool>(
    linear: &[f32],
    w: usize,
    h: usize,
    bgra: &mut [u8],
) {
    const STEP1: f32 = 0.754_877_7;
    const STEP2: f32 = 0.569_840_3;
    let padded_w = w + 2;
    let src_stride = w * 3;
    let dst_stride = padded_w * 4;
    for y in 0..h {
        let src_row = &linear[y * src_stride..(y + 1) * src_stride];
        let dst_row = &mut bgra[(y + 1) * dst_stride..(y + 2) * dst_stride];
        let dst_pixels = dst_row.as_chunks_mut::<4>().0;
        let mut h1 = fast_fract_nonneg(y as f32 * STEP2);
        let mut h2 = fast_fract_nonneg((y.wrapping_add(31)) as f32 * STEP1 + 17.0 * STEP2);

        for (src_px, dst_px) in src_row
            .as_chunks::<3>()
            .0
            .iter()
            .zip(dst_pixels[1..=w].iter_mut())
        {
            let dither = (h1 + h2 - 1.0) * 0.5;
            h1 += STEP1;
            if h1 >= 1.0 {
                h1 -= 1.0;
            }
            h2 += STEP2;
            if h2 >= 1.0 {
                h2 -= 1.0;
            }
            let r = linear_to_srgb_unit(src_px[0]);
            let g = linear_to_srgb_unit(src_px[1]);
            let b = linear_to_srgb_unit(src_px[2]);
            *dst_px = vibrant_srgb_to_bgra_pixel::<LIGHT>(r, g, b, dither);
        }
        dst_pixels[0] = dst_pixels[1];
        dst_pixels[w + 1] = dst_pixels[w];
    }
    replicate_padded_row_borders(bgra, padded_w, h);
}

fn pack_linear_vibrant_to_bgra_padded(
    linear: &[f32],
    w: usize,
    h: usize,
    is_light: bool,
    bgra: &mut [u8],
) {
    if is_light {
        pack_linear_vibrant_to_bgra_padded_inner::<true>(linear, w, h, bgra);
    } else {
        pack_linear_vibrant_to_bgra_padded_inner::<false>(linear, w, h, bgra);
    }
}

fn pack_rgb_vibrant_passthrough_to_bgra_padded_inner<const LIGHT: bool>(
    rgb: &[u8],
    w: usize,
    h: usize,
    bgra: &mut [u8],
) {
    const STEP1: f32 = 0.754_877_7;
    const STEP2: f32 = 0.569_840_3;
    let padded_w = w + 2;
    let src_stride = w * 3;
    let dst_stride = padded_w * 4;
    for y in 0..h {
        let src_row = &rgb[y * src_stride..(y + 1) * src_stride];
        let dst_row = &mut bgra[(y + 1) * dst_stride..(y + 2) * dst_stride];
        let dst_pixels = dst_row.as_chunks_mut::<4>().0;
        let mut h1 = fast_fract_nonneg(y as f32 * STEP2);
        let mut h2 = fast_fract_nonneg((y.wrapping_add(31)) as f32 * STEP1 + 17.0 * STEP2);

        for (src_px, dst_px) in src_row
            .as_chunks::<3>()
            .0
            .iter()
            .zip(dst_pixels[1..=w].iter_mut())
        {
            let dither = (h1 + h2 - 1.0) * 0.5;
            h1 += STEP1;
            if h1 >= 1.0 {
                h1 -= 1.0;
            }
            h2 += STEP2;
            if h2 >= 1.0 {
                h2 -= 1.0;
            }
            let r = SRGB_UNIT_LUT[usize::from(src_px[0])];
            let g = SRGB_UNIT_LUT[usize::from(src_px[1])];
            let b = SRGB_UNIT_LUT[usize::from(src_px[2])];
            *dst_px = vibrant_srgb_to_bgra_pixel::<LIGHT>(r, g, b, dither);
        }
        dst_pixels[0] = dst_pixels[1];
        dst_pixels[w + 1] = dst_pixels[w];
    }
    replicate_padded_row_borders(bgra, padded_w, h);
}

fn pack_rgb_vibrant_passthrough_to_bgra_padded(
    rgb: &[u8],
    w: usize,
    h: usize,
    is_light: bool,
    bgra: &mut [u8],
) {
    if is_light {
        pack_rgb_vibrant_passthrough_to_bgra_padded_inner::<true>(rgb, w, h, bgra);
    } else {
        pack_rgb_vibrant_passthrough_to_bgra_padded_inner::<false>(rgb, w, h, bgra);
    }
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
    let mut scratch = AcrylicBlurScratch::new();
    scratch.build_blurred_backdrop_image(
        width,
        height,
        rgb_pixels,
        blur_radius_px,
        downscale_factor,
    )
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
    let mut scratch = AcrylicBlurScratch::new();
    scratch.build_blurred_backdrop_image_padded(
        width,
        height,
        rgb_pixels,
        blur_radius_px,
        downscale_factor,
    )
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
    let mut scratch = AcrylicBlurScratch::new();
    scratch.build_vibrant_backdrop_image_padded(
        width,
        height,
        rgb_pixels,
        blur_radius_px,
        downscale_factor,
        is_light,
    )
}

fn box_blur_horizontal(src: &[f32], dst: &mut [f32], w: usize, h: usize, radius: usize) {
    let window_len = (radius * 2 + 1) as f32;
    let inv = 1.0 / window_len;
    let last_x = w - 1;
    let stride = w * 3;
    let has_interior = w > radius * 2 + 1;
    let mid_end = w.saturating_sub(radius + 1);

    for y in 0..h {
        let row_start = y * stride;
        let src_row = &src[row_start..row_start + stride];
        let dst_row = &mut dst[row_start..row_start + stride];
        let src_px = src_row.as_chunks::<3>().0;
        let dst_px = dst_row.as_chunks_mut::<3>().0;

        let first = src_px[0];
        let first_scale = radius as f32 + 1.0;
        let mut sum_r = first[0] * first_scale;
        let mut sum_g = first[1] * first_scale;
        let mut sum_b = first[2] * first_scale;
        for dx in 1..=radius {
            let p = src_px[dx.min(last_x)];
            sum_r += p[0];
            sum_g += p[1];
            sum_b += p[2];
        }

        if has_interior {
            let last = src_px[last_x];
            // Left clamped edge: `sub_x == 0`, `add_x == x + radius + 1`.
            for x in 0..radius {
                dst_px[x] = [sum_r * inv, sum_g * inv, sum_b * inv];
                let add = src_px[x + radius + 1];
                sum_r += add[0] - first[0];
                sum_g += add[1] - first[1];
                sum_b += add[2] - first[2];
            }
            // Unclamped interior span (zero clamping or bounds checks per pixel).
            for ((out, add), sub) in dst_px[radius..mid_end]
                .iter_mut()
                .zip(&src_px[(radius * 2 + 1)..=(mid_end + radius)])
                .zip(&src_px[0..(mid_end - radius)])
            {
                *out = [sum_r * inv, sum_g * inv, sum_b * inv];
                sum_r += add[0] - sub[0];
                sum_g += add[1] - sub[1];
                sum_b += add[2] - sub[2];
            }
            // Right clamped edge: `add_x == last_x`, `sub_x == x - radius`.
            for x in mid_end..w {
                dst_px[x] = [sum_r * inv, sum_g * inv, sum_b * inv];
                let sub = src_px[x - radius];
                sum_r += last[0] - sub[0];
                sum_g += last[1] - sub[1];
                sum_b += last[2] - sub[2];
            }
        } else {
            for (x, out) in dst_px.iter_mut().enumerate() {
                *out = [sum_r * inv, sum_g * inv, sum_b * inv];
                let add = src_px[(x + radius + 1).min(last_x)];
                let sub = src_px[x.saturating_sub(radius)];
                sum_r += add[0] - sub[0];
                sum_g += add[1] - sub[1];
                sum_b += add[2] - sub[2];
            }
        }
    }
}

fn box_blur_vertical(
    src: &[f32],
    dst: &mut [f32],
    w: usize,
    h: usize,
    radius: usize,
    sums_buf: &mut Vec<f32>,
) {
    let window_len = (radius * 2 + 1) as f32;
    let inv = 1.0 / window_len;
    let stride = w * 3;
    let last_y = h - 1;

    // Flat contiguous `stride`-wide sliding-window accumulator keeps every read/write sequential
    // in L1 cache and enables direct LLVM SIMD vectorization across all RGB channels.
    if sums_buf.len() < stride {
        sums_buf.resize(stride, 0.0);
    }
    let sums = &mut sums_buf[..stride];

    let first_scale = radius as f32 + 1.0;
    let row0 = &src[..stride];
    for (sum, &p) in sums.iter_mut().zip(row0) {
        *sum = p * first_scale;
    }
    for dy in 1..=radius {
        let base = dy.min(last_y) * stride;
        let row = &src[base..base + stride];
        for (sum, &p) in sums.iter_mut().zip(row) {
            *sum += p;
        }
    }

    for y in 0..h {
        let out_base = y * stride;
        let add_base = (y + radius + 1).min(last_y) * stride;
        let sub_base = y.saturating_sub(radius) * stride;

        let out_row = &mut dst[out_base..out_base + stride];
        let add_row = &src[add_base..add_base + stride];
        let sub_row = &src[sub_base..sub_base + stride];

        for (((out, sum), &add), &sub) in out_row
            .iter_mut()
            .zip(sums.iter_mut())
            .zip(add_row)
            .zip(sub_row)
        {
            *out = *sum * inv;
            *sum += add - sub;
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

fn build_frosted_grain_image(size_px: u32) -> Arc<RenderImage> {
    let kernel = build_high_pass_grain_kernel();
    let mask = GRAIN_KERNEL_SIZE - 1;
    let dim = size_px as usize;
    let mut bgra = Vec::with_capacity(dim * dim * 4);
    for y in 0..dim {
        let ky = (y & mask) * GRAIN_KERNEL_SIZE;
        for x in 0..dim {
            let v = kernel[ky + (x & mask)];
            if v >= 0.0 {
                let a = f32_to_u8_clamped((v * 7.5).round().clamp(0.0, 8.0));
                bgra.extend_from_slice(&[255, 255, 255, a]);
            } else {
                let a = f32_to_u8_clamped((-v * 5.5).round().clamp(0.0, 6.0));
                bgra.extend_from_slice(&[0, 0, 0, a]);
            }
        }
    }
    let rgba_buf = RgbaImage::from_raw(size_px, size_px, bgra)
        .expect("frosted grain dimensions match buffer size");
    Arc::new(RenderImage::new(smallvec![Frame::new(rgba_buf)]))
}

/// Returns the single process-wide `256×256` (256 KiB) seamless high-pass frosted micro-grain
/// texture shared by floating acrylic surfaces in [`BackdropQualityTier::Full`].
fn frosted_grain_image() -> Arc<RenderImage> {
    static SHARED_GRAIN: OnceLock<Arc<RenderImage>> = OnceLock::new();
    Arc::clone(SHARED_GRAIN.get_or_init(|| build_frosted_grain_image(FROSTED_GRAIN_SIZE)))
}

/// Non-interactive GPUI element painting frosted acrylic blur, pre-blended sRGB tint gradient,
/// compact `256×256` frosted micro-grain (only on floating surfaces in `Full` tier), and crisp
/// non-blurred specular top catchlight inside its parent bounds.
///
/// Early-returns with zero draw calls when `theme.acrylic_blur` is `false`.
#[derive(Clone, Copy, Debug)]
enum AcrylicRadii {
    Design(Corners<f32>),
    RawPixels(Corners<Pixels>),
}

impl Default for AcrylicRadii {
    #[inline]
    fn default() -> Self {
        Self::Design(Corners::all(0.0))
    }
}

pub struct AcrylicBackdrop {
    kind: AcrylicSurfaceKind,
    base_color: Hsla,
    corner_radii: AcrylicRadii,
    quality_tier: Option<BackdropQualityTier>,
    theme: ComponentTheme,
}

impl AcrylicBackdrop {
    #[must_use]
    pub fn new(kind: AcrylicSurfaceKind, base_color: Hsla, theme: &ComponentTheme) -> Self {
        Self {
            kind,
            base_color,
            corner_radii: AcrylicRadii::default(),
            quality_tier: None,
            theme: *theme,
        }
    }

    /// Sets an explicit [`BackdropQualityTier`] (defaults to resolving from `MotionPolicy::from_cx`
    /// and `theme.high_contrast` during `paint`).
    pub fn quality_tier(mut self, tier: BackdropQualityTier) -> Self {
        self.quality_tier = Some(tier);
        self
    }

    /// Sets a uniform `100%`-authored corner radius in design pixels that scales automatically
    /// with `window.rem_size()` during paint to match parent `.rounded(ui_rem(...))` containers.
    pub fn radius(mut self, radius_px: f32) -> Self {
        self.corner_radii = AcrylicRadii::Design(Corners::all(radius_px.max(0.0)));
        self
    }

    /// Sets per-corner `100%`-authored corner radii scaled automatically with `window.rem_size()`.
    pub fn corner_radii_design(mut self, radii: Corners<f32>) -> Self {
        self.corner_radii = AcrylicRadii::Design(radii);
        self
    }

    /// Sets pre-scaled corner radii directly in logical viewport [`Pixels`].
    pub fn corner_radii(mut self, radii: Corners<Pixels>) -> Self {
        self.corner_radii = AcrylicRadii::RawPixels(radii);
        self
    }

    /// Resolves the effective [`BackdropQualityTier`] for `self` given `policy`.
    #[inline]
    #[must_use]
    pub fn resolved_quality_tier(&self, policy: &MotionPolicy) -> BackdropQualityTier {
        if self.theme.high_contrast || !self.theme.acrylic_blur {
            return BackdropQualityTier::Flat;
        }
        self.quality_tier
            .unwrap_or_else(|| BackdropQualityTier::from_policy(policy, self.theme.high_contrast))
    }

    /// Computes the exact draw-pass plan for this backdrop at `tier`.
    #[must_use]
    pub const fn paint_plan(
        &self,
        tier: BackdropQualityTier,
        has_blur_image: bool,
    ) -> AcrylicPaintPlan {
        if !self.theme.acrylic_blur {
            return AcrylicPaintPlan {
                paints_blur_image: false,
                paints_gradient: false,
                paints_solid_fill: false,
                uses_oklab: false,
                paints_grain: false,
                inset_shadow_count: 0,
                paints_top_rim: false,
            };
        }
        match (self.kind, tier) {
            (
                AcrylicSurfaceKind::FloatingModal | AcrylicSurfaceKind::FloatingPopover,
                BackdropQualityTier::Full,
            ) => AcrylicPaintPlan {
                paints_blur_image: has_blur_image,
                paints_gradient: true,
                paints_solid_fill: false,
                uses_oklab: false,
                paints_grain: true,
                inset_shadow_count: 1,
                paints_top_rim: false,
            },
            (
                AcrylicSurfaceKind::FloatingModal | AcrylicSurfaceKind::FloatingPopover,
                BackdropQualityTier::BalancedLite,
            ) => AcrylicPaintPlan {
                paints_blur_image: has_blur_image,
                paints_gradient: true,
                paints_solid_fill: false,
                uses_oklab: false,
                paints_grain: false,
                inset_shadow_count: 0,
                paints_top_rim: false,
            },
            (
                AcrylicSurfaceKind::FloatingModal | AcrylicSurfaceKind::FloatingPopover,
                BackdropQualityTier::Flat,
            ) => AcrylicPaintPlan {
                paints_blur_image: false,
                paints_gradient: false,
                paints_solid_fill: true,
                uses_oklab: false,
                paints_grain: false,
                inset_shadow_count: 0,
                paints_top_rim: false,
            },
            (AcrylicSurfaceKind::DockedPanel, BackdropQualityTier::Full) => AcrylicPaintPlan {
                paints_blur_image: false,
                paints_gradient: false,
                paints_solid_fill: false,
                uses_oklab: false,
                paints_grain: false,
                inset_shadow_count: 0,
                paints_top_rim: true,
            },
            (AcrylicSurfaceKind::DockedPanel | AcrylicSurfaceKind::CardSurface, _) => {
                AcrylicPaintPlan {
                    paints_blur_image: false,
                    paints_gradient: false,
                    paints_solid_fill: false,
                    uses_oklab: false,
                    paints_grain: false,
                    inset_shadow_count: 0,
                    paints_top_rim: false,
                }
            }
        }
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

        let raw_radii = match self.corner_radii {
            AcrylicRadii::Design(design) => {
                crate::scale::UiScale::from_window(window).scale_corner_radii(design)
            }
            AcrylicRadii::RawPixels(raw) => raw,
        };
        let radii = raw_radii.clamp_radii_for_quad_size(bounds.size);
        let policy = MotionPolicy::from_cx(cx);
        let tier = self.resolved_quality_tier(&policy);
        let white_ink: Hsla = rgba(0xFFFF_FFFF).into();

        match self.kind {
            AcrylicSurfaceKind::FloatingModal | AcrylicSurfaceKind::FloatingPopover => {
                let is_modal = self.kind == AcrylicSurfaceKind::FloatingModal;
                let cached = if tier == BackdropQualityTier::Flat {
                    None
                } else {
                    let window_id = window.window_handle().window_id();
                    cx.try_global::<WindowBackdropBlurMap>().and_then(|map| {
                        let layer = map.get_window_layer(window_id)?;
                        let img = layer.image.as_ref()?;
                        Some((Arc::clone(img), layer.viewport_bounds))
                    })
                };
                let plan = self.paint_plan(tier, cached.is_some());

                // Flat tier (LowEnd / Minimal / Off / High Contrast): single fast solid quad fill,
                // zero image sampling, zero gradient shader, zero grain, zero inset shadows.
                if plan.paints_solid_fill {
                    window.paint_quad(fill(bounds, self.base_color).corner_radii(radii));
                    return;
                }

                // 1) Cropped real-time blurred & vibrancy-equalized workspace snapshot.
                if plan.paints_blur_image
                    && let Some((img, viewport_bounds)) = cached
                {
                    let _ = window.paint_image(bounds, viewport_bounds, radii, img, 0, false);
                }

                // 2) Pre-blended sRGB frosted luminosity tint gradient (avoids per-pixel Oklab pow()).
                if plan.paints_gradient {
                    let base_a = self.base_color.a.clamp(0.40, 1.0);
                    let chrome_a = self.theme.surface.a.clamp(0.40, 1.0);
                    let (top_a, bot_a) = if plan.paints_blur_image {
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
                            .color_space(ColorSpace::Srgb),
                        )
                        .corner_radii(radii),
                    );
                }

                // 3) Compact single 256×256 seamless frosted micro-grain (Full tier only).
                if plan.paints_grain {
                    let grain = frosted_grain_image();
                    let _ = window.paint_image(bounds, bounds, radii, grain, 0, false);
                }

                // 4) Single crisp non-blurred top specular catchlight (Full tier only; 0 blurred
                //    inset shadows — outer container border supplies perimeter definition).
                if plan.inset_shadow_count > 0
                    && bounds.size.width > px(4.0)
                    && bounds.size.height > px(4.0)
                {
                    let top_catchlight = [BoxShadow {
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
                    }];
                    window.paint_inset_shadows(bounds, radii, &top_catchlight);
                }
            }
            AcrylicSurfaceKind::DockedPanel => {
                // Zero grain overdraw on docked chrome; crisp 1px architectural top catchlight
                // in Full tier only so OS DWM Acrylic / Mica shines through cleanly.
                let plan = self.paint_plan(tier, false);
                if plan.paints_top_rim && bounds.size.height > px(2.0) {
                    let rim = white_ink.alpha(if self.theme.is_light { 0.55 } else { 0.065 });
                    window.paint_quad(fill(
                        Bounds::new(bounds.origin, size(bounds.size.width, px(1.0))),
                        rim,
                    ));
                }
            }
            AcrylicSurfaceKind::CardSurface => {
                // Card/SettingsGroup borders already provide crisp 1px separation; avoid issuing
                // 20–50 extra inset SDF shadow shader passes per frame inside settings panels.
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
        for y in 0..u8::try_from(h).unwrap() {
            for x in 0..u8::try_from(w).unwrap() {
                rgb.push(x * 32);
                rgb.push(y * 42);
                rgb.push((x + y) * 18);
            }
        }

        let unpadded = build_blurred_backdrop_image(w, h, &rgb, 16.0, 4.0).unwrap();
        let padded = build_blurred_backdrop_image_padded(w, h, &rgb, 16.0, 4.0).unwrap();
        let pw = (w + 2) as usize;
        let ph = (h + 2) as usize;
        assert_eq!(
            padded.size(0),
            size(
                i32::try_from(pw).unwrap().into(),
                i32::try_from(ph).unwrap().into()
            )
        );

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
                NOISE_TEXTURE_SIZE.cast_signed().into(),
                NOISE_TEXTURE_SIZE.cast_signed().into()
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

    #[gpui_kit::test]
    fn window_backdrop_blur_map_isolates_windows_and_returns_replaced_images(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        let win_a = cx
            .open_window(size(px(320.0), px(240.0)), |_, _| gpui_kit::Empty)
            .window_id();
        let win_b = cx
            .open_window(size(px(320.0), px(240.0)), |_, _| gpui_kit::Empty)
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
        let mut sums = Vec::new();
        for radius in [1usize, 2, 4, 12] {
            let mut dst = vec![0.0f32; src.len()];
            box_blur_vertical(&src, &mut dst, w, h, radius, &mut sums);

            let win = (radius * 2 + 1) as f32;
            for y in 0..h {
                for x in 0..w {
                    for c in 0..3 {
                        let mut acc = 0.0f32;
                        let radius_i = radius.cast_signed();
                        let max_y = (h - 1).cast_signed();
                        let y_i = y.cast_signed();
                        for dy in -radius_i..=radius_i {
                            let sy = (y_i + dy).clamp(0, max_y).cast_unsigned();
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
        for y in 0..u8::try_from(h).unwrap() {
            for x in 0..u8::try_from(w).unwrap() {
                // Distinct muted blue-teal gradient to verify vibrancy boost and edge replication.
                rgb.push(40 + x * 4);
                rgb.push(70 + y * 6);
                rgb.push(120 + x * 3);
            }
        }

        let dark_img = build_vibrant_backdrop_image_padded(w, h, &rgb, 18.0, 2.0, false).unwrap();
        let light_img = build_vibrant_backdrop_image_padded(w, h, &rgb, 18.0, 2.0, true).unwrap();
        let plain_img = build_blurred_backdrop_image_padded(w, h, &rgb, 18.0, 2.0).unwrap();

        let pw = (w + 2) as usize;
        let ph = (h + 2) as usize;
        let pw_i32 = i32::try_from(pw).unwrap();
        let ph_i32 = i32::try_from(ph).unwrap();
        assert_eq!(dark_img.size(0), size(pw_i32.into(), ph_i32.into()));
        assert_eq!(light_img.size(0), size(pw_i32.into(), ph_i32.into()));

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
    fn frosted_grain_image_is_cached_compact_vram_and_low_alpha() {
        let a = frosted_grain_image();
        let b = frosted_grain_image();
        assert_eq!(a.id, b.id);
        assert_eq!(
            a.size(0),
            size(
                FROSTED_GRAIN_SIZE.cast_signed().into(),
                FROSTED_GRAIN_SIZE.cast_signed().into()
            )
        );

        let bytes = a.as_bytes(0).unwrap();
        // VRAM budget: single compact texture <= 256 KiB.
        assert!(
            bytes.len() <= 256 * 1024,
            "frosted grain VRAM {} B exceeded 256 KiB cap",
            bytes.len()
        );
        let mut pos_count = 0usize;
        let mut neg_count = 0usize;
        for px_bgra in bytes.as_chunks::<4>().0 {
            assert!(px_bgra[3] <= 8, "alpha {} exceeded cap 8", px_bgra[3]);
            if px_bgra[2] == 255 {
                pos_count += 1;
            } else {
                neg_count += 1;
            }
        }
        assert!(pos_count > 0 && neg_count > 0);
    }

    #[test]
    fn backdrop_quality_tier_and_paint_plan_invariants() {
        let ultra = MotionPolicy::ultra();
        let balanced = MotionPolicy::balanced();
        let mut reduced = MotionPolicy::balanced();
        reduced.animated_shadows = false;
        let low_end = MotionPolicy::low_end();
        let minimal = MotionPolicy::minimal();
        let off = MotionPolicy::instant();

        assert_eq!(
            BackdropQualityTier::from_policy(&ultra, false),
            BackdropQualityTier::Full
        );
        assert_eq!(
            BackdropQualityTier::from_policy(&balanced, false),
            BackdropQualityTier::Full
        );
        assert_eq!(
            BackdropQualityTier::from_policy(&reduced, false),
            BackdropQualityTier::BalancedLite
        );
        assert_eq!(
            BackdropQualityTier::from_policy(&low_end, false),
            BackdropQualityTier::Flat
        );
        assert_eq!(
            BackdropQualityTier::from_policy(&minimal, false),
            BackdropQualityTier::Flat
        );
        assert_eq!(
            BackdropQualityTier::from_policy(&off, false),
            BackdropQualityTier::Flat
        );
        assert_eq!(
            BackdropQualityTier::from_policy(&ultra, true),
            BackdropQualityTier::Flat
        );

        let theme = ComponentTheme {
            acrylic_blur: true,
            ..ComponentTheme::dark_default()
        };
        let modal = AcrylicBackdrop::new(AcrylicSurfaceKind::FloatingModal, theme.modal_bg, &theme);

        let full_plan = modal.paint_plan(BackdropQualityTier::Full, true);
        assert!(full_plan.paints_blur_image);
        assert!(full_plan.paints_gradient);
        assert!(!full_plan.uses_oklab);
        assert!(full_plan.paints_grain);
        assert_eq!(full_plan.inset_shadow_count, 1);

        let lite_plan = modal.paint_plan(BackdropQualityTier::BalancedLite, true);
        assert!(lite_plan.paints_blur_image);
        assert!(!lite_plan.uses_oklab);
        assert!(!lite_plan.paints_grain);
        assert_eq!(lite_plan.inset_shadow_count, 0);

        let flat_plan = modal.paint_plan(BackdropQualityTier::Flat, true);
        assert!(!flat_plan.paints_blur_image);
        assert!(!flat_plan.paints_gradient);
        assert!(flat_plan.paints_solid_fill);
        assert!(!flat_plan.uses_oklab);
        assert!(!flat_plan.paints_grain);
        assert_eq!(flat_plan.inset_shadow_count, 0);

        let docked = AcrylicBackdrop::new(AcrylicSurfaceKind::DockedPanel, theme.surface, &theme);
        for tier in [
            BackdropQualityTier::Full,
            BackdropQualityTier::BalancedLite,
            BackdropQualityTier::Flat,
        ] {
            let plan = docked.paint_plan(tier, true);
            assert!(!plan.paints_grain, "DockedPanel must never paint grain");
            assert_eq!(plan.inset_shadow_count, 0);
        }

        let card = AcrylicBackdrop::new(AcrylicSurfaceKind::CardSurface, theme.surface, &theme);
        for tier in [
            BackdropQualityTier::Full,
            BackdropQualityTier::BalancedLite,
            BackdropQualityTier::Flat,
        ] {
            let plan = card.paint_plan(tier, true);
            assert!(!plan.paints_blur_image);
            assert!(!plan.paints_grain);
            assert_eq!(plan.inset_shadow_count, 0);
        }
    }

    #[test]
    fn linear_and_srgb_luts_match_exact_math_within_half_lsb() {
        const FINE_LIMIT: f32 = 1.0 / 256.0;
        for i in 0..=255u8 {
            let norm = f32::from(i) / 255.0;
            assert!(
                (SRGB_TO_LINEAR_LUT[usize::from(i)] - norm * norm).abs() < 1e-6,
                "SRGB_TO_LINEAR_LUT mismatch at {i}"
            );
            assert!(
                (SRGB_UNIT_LUT[usize::from(i)] - norm).abs() < 1e-6,
                "SRGB_UNIT_LUT mismatch at {i}"
            );
        }

        assert_eq!(linear_to_srgb_unit(-0.5), 0.0);
        assert_eq!(linear_to_srgb_unit(0.0), 0.0);
        assert_eq!(linear_to_srgb_unit(f32::NAN), 0.0);
        assert_eq!(linear_to_srgb_unit(1.0), 1.0);
        assert_eq!(linear_to_srgb_unit(1.5), 1.0);

        // Dense verification across both fine shadow region and full [0, 1] range.
        for step in 0..=2000usize {
            let v_fine = (step as f32 / 2000.0) * FINE_LIMIT;
            let err_fine = (linear_to_srgb_unit(v_fine) - v_fine.sqrt()).abs() * 255.0;
            assert!(
                err_fine <= 0.55,
                "fine LUT error too high at v={v_fine}: {err_fine} LSB"
            );

            let v_full = step as f32 / 2000.0;
            let err_full = (linear_to_srgb_unit(v_full) - v_full.sqrt()).abs() * 255.0;
            assert!(
                err_full <= 0.55,
                "coarse LUT error too high at v={v_full}: {err_full} LSB"
            );
        }
    }

    #[test]
    fn acrylic_blur_scratch_reuses_allocations_and_matches_free_functions() {
        let w = 24u32;
        let h = 16u32;
        let mut scratch = AcrylicBlurScratch::new();
        {
            let rgb = scratch.prepare_rgb(w, h).unwrap();
            assert_eq!(rgb.len(), (w * h * 3) as usize);
        }
        scratch.fill_rgb_vertical_gradient(
            0,
            0,
            w as usize,
            h as usize,
            [20, 40, 80],
            [90, 60, 140],
        );
        scratch.fill_rgb_rect(4, 3, 20, 12, [180, 120, 60]);
        scratch.fill_rgb_span(14, 2, 22, [100, 100, 100]);

        let rgb_copy = scratch.rgb_buffer().to_vec();
        let expected_plain =
            build_blurred_backdrop_image_padded(w, h, &rgb_copy, 16.0, 2.0).unwrap();
        let expected_vibrant =
            build_vibrant_backdrop_image_padded(w, h, &rgb_copy, 16.0, 2.0, false).unwrap();

        let from_rgb_plain = scratch.build_blurred_from_rgb_padded(16.0, 2.0).unwrap();
        let from_rgb_vibrant = scratch
            .build_vibrant_from_rgb_padded(16.0, 2.0, false)
            .unwrap();
        assert_eq!(
            from_rgb_plain.as_bytes(0).unwrap(),
            expected_plain.as_bytes(0).unwrap()
        );
        assert_eq!(
            from_rgb_vibrant.as_bytes(0).unwrap(),
            expected_vibrant.as_bytes(0).unwrap()
        );

        let bgra_first = scratch
            .build_vibrant_bgra_padded(w, h, &rgb_copy, 16.0, 2.0, false)
            .unwrap()
            .to_vec();
        assert_eq!(bgra_first.as_slice(), expected_vibrant.as_bytes(0).unwrap());

        // Capture heap pointers & capacities after warm-up; subsequent rebuilds at the same
        // resolution must reuse every retained buffer with zero reallocations.
        let rgb_ptr = scratch.rgb.as_ptr();
        let lin_a_ptr = scratch.work.linear_a.as_ptr();
        let lin_b_ptr = scratch.work.linear_b.as_ptr();
        let halo_ptr = scratch.work.halo.as_ptr();
        let sums_ptr = scratch.work.vertical_sums.as_ptr();
        let bgra_ptr = scratch.bgra.as_ptr();

        let _ = scratch.prepare_rgb(w, h).unwrap();
        scratch.fill_rgb_rect(0, 0, w as usize, h as usize, [45, 75, 115]);
        let _ = scratch
            .build_vibrant_bgra_padded(w, h, &rgb_copy, 16.0, 2.0, true)
            .unwrap();

        assert_eq!(scratch.rgb.as_ptr(), rgb_ptr);
        assert_eq!(scratch.work.linear_a.as_ptr(), lin_a_ptr);
        assert_eq!(scratch.work.linear_b.as_ptr(), lin_b_ptr);
        assert_eq!(scratch.work.halo.as_ptr(), halo_ptr);
        assert_eq!(scratch.work.vertical_sums.as_ptr(), sums_ptr);
        assert_eq!(scratch.bgra.as_ptr(), bgra_ptr);

        scratch.clear_buffers();
        assert_eq!(scratch.dimensions(), (0, 0));
        assert_eq!(scratch.rgb_buffer(), &[] as &[u8]);
    }

    #[test]
    fn fast_rgb_span_rect_and_gradient_helpers_match_naive_fill() {
        let w = 73usize;
        let h = 11usize;
        let mut fast = vec![0u8; w * h * 3];
        let mut naive = vec![0u8; w * h * 3];

        // Chromatic wide span (> 16 pixels) exercises doubling copy_within.
        fill_rgb_rect(&mut fast, w, h, 3, 2, 70, 9, [12, 134, 245]);
        for y in 2..9 {
            for x in 3..70 {
                let i = (y * w + x) * 3;
                naive[i] = 12;
                naive[i + 1] = 134;
                naive[i + 2] = 245;
            }
        }
        assert_eq!(fast, naive);

        // Grayscale memset fast path.
        fill_rgb_rect(&mut fast, w, h, 0, 0, w, 2, [77, 77, 77]);
        for y in 0..2 {
            for x in 0..w {
                let i = (y * w + x) * 3;
                naive[i] = 77;
                naive[i + 1] = 77;
                naive[i + 2] = 77;
            }
        }
        assert_eq!(fast, naive);

        // Vertical gradient endpoints must match top and bottom colors exactly.
        let mut grad = vec![0u8; 20 * 5 * 3];
        fill_rgb_vertical_gradient(&mut grad, 20, 5, 2, 1, 18, 5, [10, 20, 30], [90, 100, 110]);
        for x in 2..18 {
            let top_i = (20 + x) * 3;
            let bot_i = (4 * 20 + x) * 3;
            assert_eq!(&grad[top_i..top_i + 3], &[10, 20, 30]);
            assert_eq!(&grad[bot_i..bot_i + 3], &[90, 100, 110]);
        }
    }
}
