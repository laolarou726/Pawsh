//! Real-time in-app frosted acrylic backdrop blur, 1:1 micro-grain, and machined glass bevel depth.
//!
//! GPUI 0.3's `WindowBackgroundAppearance::Blurred` blurs content *behind* the OS window via the
//! platform compositor, while offering no in-scene `backdrop-filter: blur()`. [`AcrylicBackdrop`]
//! fills that gap for in-app floating modals, popovers, menus, tooltips, toasts, and docked
//! panels:
//!
//! - Floating surfaces sample an isotropic, edge-padded IEC 61966-2-1 linear-light dual-scale
//!   Gaussian-blurred and vibrancy-equalized snapshot of the live workspace stored per-window in
//!   [`WindowBackdropBlurMap`], clipped to the surface's rounded corners via GPUI's SDF
//!   `paint_image` path, then layer a calibrated sRGB frosted luminosity gradient, crisp 1:1
//!   physical-pixel tiled `256×256` high-pass micro-grain (in [`BackdropQualityTier::Full`]), and
//!   two crisp non-blurred (`blur_radius = 0`) specular glass bevels (top catchlight + 1px inner
//!   perimeter rim).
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
use smallvec::{SmallVec, smallvec};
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

/// Exact separable Gaussian convolution cutoff (in texels). Below or at this threshold we run an
/// exact continuous-sigma Gaussian kernel (eliminating integer box-blur jumps and sidelobes); above
/// it we switch smoothly to an $O(W \cdot H)$ 4-pass Kovesi mixed-width separable box blur.
const EXACT_GAUSSIAN_MAX_SIGMA: f32 = 3.5;
const MAX_EXACT_GAUSSIAN_RADIUS: usize = 9;

/// Computes 3 mixed-width separable box-blur radii whose combined variance closely matches a
/// Gaussian kernel with standard deviation `sigma` (Peter Kovesi's decomposition).
fn box_blur_radii_for_sigma(sigma: f32) -> [usize; 3] {
    let s = sigma.clamp(0.5, 48.0);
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

/// Computes 4 mixed-width separable box-blur radii matching a Gaussian with standard deviation
/// `sigma` (Peter Kovesi's 4-pass decomposition: `< 0.35%` L∞ error vs ideal Gaussian and finer
/// continuous variance stepping than 3-pass).
fn box_blur_radii_4_for_sigma(sigma: f32) -> [usize; 4] {
    let s = sigma.clamp(0.5, 48.0);
    let w_ideal = ((12.0 * s * s / 4.0) + 1.0).sqrt();
    let mut wl = f32_to_usize_nonneg(w_ideal.floor());
    if wl.is_multiple_of(2) {
        wl = wl.saturating_sub(1);
    }
    wl = wl.max(1);
    let wu = wl + 2;
    let wl_f = wl as f32;
    let m_ideal = (12.0 * s * s - 4.0 * wl_f * wl_f - 16.0 * wl_f - 12.0) / (-4.0 * wl_f - 4.0);
    let r_lo = (wl - 1) / 2;
    let r_hi = (wu - 1) / 2;
    let max_m = if r_lo == 0 { 3.0 } else { 4.0 };
    let m = f32_to_usize_nonneg(m_ideal.round().clamp(0.0, max_m));
    [
        if 0 < m { r_lo } else { r_hi },
        if 1 < m { r_lo } else { r_hi },
        if 2 < m { r_lo } else { r_hi },
        if 3 < m { r_lo } else { r_hi },
    ]
}

/// Builds a normalized symmetric 1D Gaussian half-kernel `[w_0, w_1, ..., w_r]` where
/// `w_0 + 2 * sum_{k=1..=r} w_k == 1.0`.
fn gaussian_half_kernel_1d(sigma: f32) -> ([f32; MAX_EXACT_GAUSSIAN_RADIUS + 1], usize) {
    let s = sigma.clamp(0.25, EXACT_GAUSSIAN_MAX_SIGMA);
    let r = f32_to_usize_nonneg((s * 2.6).ceil()).clamp(1, MAX_EXACT_GAUSSIAN_RADIUS);
    let inv_2s2 = 0.5 / (s * s);
    let mut weights = [0.0f32; MAX_EXACT_GAUSSIAN_RADIUS + 1];
    weights[0] = 1.0;
    let mut sum = 1.0f32;
    for (k, slot) in weights.iter_mut().enumerate().take(r + 1).skip(1) {
        let kf = k as f32;
        let w = (-kf * kf * inv_2s2).exp();
        *slot = w;
        sum += 2.0 * w;
    }
    let inv_sum = 1.0 / sum;
    for slot in weights.iter_mut().take(r + 1) {
        *slot *= inv_sum;
    }
    (weights, r)
}

/// Compile-time exact IEC 61966-2-1 sRGB EOTF (`u8` -> linear `[0.0, 1.0]`).
///
/// Evaluates `((u + 0.055) / 1.055)^2.4 = b^2 * b^(2/5)` via `f64` Newton iteration for `y^5 = b^2`,
/// achieving bit-exact `f32` precision with zero runtime initialization overhead.
const fn srgb_u8_to_linear_exact(channel: usize) -> f32 {
    let u = channel as f64 / 255.0;
    let linear = if u <= 0.04045 {
        u / 12.92
    } else {
        let b = (u + 0.055) / 1.055;
        let t = b * b;
        let mut y = 0.5 + 0.5 * t;
        let mut iter = 0usize;
        while iter < 14 {
            let y2 = y * y;
            let y4 = y2 * y2;
            y = 0.2 * (4.0 * y + t / y4);
            iter += 1;
        }
        t * y
    };
    #[expect(
        clippy::cast_possible_truncation,
        reason = "exact IEC 61966-2-1 linear light value in [0.0, 1.0] rounds cleanly to IEEE-754 f32"
    )]
    {
        linear as f32
    }
}

/// Compile-time exact IEC 61966-2-1 sRGB `u8` -> linear `[0.0, 1.0]` LUT (zero runtime init).
const SRGB_TO_LINEAR_LUT: [f32; 256] = {
    let mut lut = [0.0f32; 256];
    let mut i = 0usize;
    while i < 256 {
        lut[i] = srgb_u8_to_linear_exact(i);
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

/// Fast SIMD-friendly IEC 61966-2-1 conversion from linear light `[0.0, 1.0]` to sRGB `[0.0, 1.0]`.
///
/// Uses the exact linear toe (`12.92 * v` for `v <= 0.0031308`) and a degree-5 minimax polynomial in
/// `v^(1/4)` above the knee (`max error < 0.012` 8-bit LSB, `0` round-trip error across `0..=255`,
/// zero `powf` calls, zero LUT cache gathers). Prevents the `2.5×` dark-shadow tail bloat caused by
/// crude gamma-2.0 `sqrt` decoding.
#[inline]
fn linear_to_srgb_unit(v: f32) -> f32 {
    if v.is_nan() || v <= 0.0 {
        return 0.0;
    }
    let c = v.min(1.0);
    if c <= 0.003_130_8 {
        return c * 12.92;
    }
    let s2 = c.sqrt().sqrt();
    let poly = ((((-5.225_205e-2 * s2 + 2.375_599_9e-1) * s2 - 5.121_575e-1) * s2 + 1.216_199)
        * s2
        + 1.731_824_3e-1)
        * s2
        - 6.253_581e-2;
    poly.clamp(0.0, 1.0)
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

/// Blends an axis-aligned floating-point rectangle `[x0..x1, y0..y1)` into a packed RGB8 buffer
/// using analytical box-filter sub-pixel area coverage in exact IEC 61966-2-1 linear light.
///
/// Preserves shift-invariant radiant energy across fractional texel boundaries (zero spatial
/// aliasing / moiré / glyph bloating when rasterizing high-frequency terminal grids into a
/// downsampled backdrop buffer), while taking the fast [`fill_rgb_rect`] path on fully covered
/// opaque interior regions.
#[allow(
    clippy::too_many_arguments,
    reason = "explicit sub-pixel rectangle bounds, buffer dimensions, color, and opacity avoid hot-loop struct allocation"
)]
#[inline]
pub fn blend_rgb_rect_aa(
    rgb: &mut [u8],
    width: usize,
    height: usize,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    color: [u8; 3],
    opacity: f32,
) {
    if width == 0 || height == 0 || !opacity.is_finite() || opacity <= 1e-4 {
        return;
    }
    let wf = width as f32;
    let hf = height as f32;
    let x0 = x0.clamp(0.0, wf);
    let x1 = x1.clamp(x0, wf);
    let y0 = y0.clamp(0.0, hf);
    let y1 = y1.clamp(y0, hf);
    if x1 <= x0 || y1 <= y0 {
        return;
    }

    let opacity = opacity.clamp(0.0, 1.0);
    let ix0 = f32_to_usize_nonneg(x0.floor()).min(width);
    let ix1 = f32_to_usize_nonneg(x1.ceil()).min(width);
    let iy0 = f32_to_usize_nonneg(y0.floor()).min(height);
    let iy1 = f32_to_usize_nonneg(y1.ceil()).min(height);
    if ix1 <= ix0 || iy1 <= iy0 {
        return;
    }

    let src_r = SRGB_TO_LINEAR_LUT[usize::from(color[0])];
    let src_g = SRGB_TO_LINEAR_LUT[usize::from(color[1])];
    let src_b = SRGB_TO_LINEAR_LUT[usize::from(color[2])];
    let row_stride = width * 3;
    let is_opaque = opacity >= 0.999;

    // Fast path for fully covered interior pixels when painting opaque background spans.
    let full_x0 = f32_to_usize_nonneg(x0.ceil()).min(width);
    let full_x1 = f32_to_usize_nonneg(x1.floor()).min(width);
    let full_y0 = f32_to_usize_nonneg(y0.ceil()).min(height);
    let full_y1 = f32_to_usize_nonneg(y1.floor()).min(height);
    let has_opaque_interior = is_opaque && full_x1 > full_x0 && full_y1 > full_y0;
    if has_opaque_interior {
        fill_rgb_rect(
            rgb, width, height, full_x0, full_y0, full_x1, full_y1, color,
        );
    }

    for y in iy0..iy1 {
        let cov_y = (((y + 1) as f32).min(y1) - (y as f32).max(y0)).clamp(0.0, 1.0);
        let row_alpha = cov_y * opacity;
        if row_alpha <= 1e-4 {
            continue;
        }
        let row_base = y * row_stride;
        if row_base + ix1 * 3 > rgb.len() {
            break;
        }
        let row_full_y = has_opaque_interior && y >= full_y0 && y < full_y1;
        for x in ix0..ix1 {
            if row_full_y && x >= full_x0 && x < full_x1 {
                continue;
            }
            let cov_x = (((x + 1) as f32).min(x1) - (x as f32).max(x0)).clamp(0.0, 1.0);
            let a = (cov_x * row_alpha).clamp(0.0, 1.0);
            if a <= 1e-4 {
                continue;
            }
            let idx = row_base + x * 3;
            if a >= 0.999 {
                rgb[idx] = color[0];
                rgb[idx + 1] = color[1];
                rgb[idx + 2] = color[2];
            } else {
                let inv = 1.0 - a;
                let dr = SRGB_TO_LINEAR_LUT[usize::from(rgb[idx])] * inv + src_r * a;
                let dg = SRGB_TO_LINEAR_LUT[usize::from(rgb[idx + 1])] * inv + src_g * a;
                let db = SRGB_TO_LINEAR_LUT[usize::from(rgb[idx + 2])] * inv + src_b * a;
                rgb[idx] = f32_to_u8_clamped(linear_to_srgb_unit(dr) * 255.0 + 0.5);
                rgb[idx + 1] = f32_to_u8_clamped(linear_to_srgb_unit(dg) * 255.0 + 0.5);
                rgb[idx + 2] = f32_to_u8_clamped(linear_to_srgb_unit(db) * 255.0 + 0.5);
            }
        }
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
        let sigma = (blur_radius_px / scale) * 0.96;
        if sigma <= EXACT_GAUSSIAN_MAX_SIGMA {
            let (weights, radius) = gaussian_half_kernel_1d(sigma);
            gaussian_blur_horizontal(&self.linear_a, scratch, w, h, &weights, radius);
            gaussian_blur_vertical(scratch, &mut self.linear_a, w, h, &weights, radius);
        } else {
            for radius in box_blur_radii_4_for_sigma(sigma) {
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
        }

        // Smooth dual-scale subsurface scatter halo for creamy optical falloff on real frosted
        // glass. Weight ramps smoothly via smoothstep across sigma in [1.0, 2.5] so dragging the
        // blur radius slider produces zero sudden discontinuity, and all 3 Kovesi box passes run
        // on the 1/2-scale halo buffer for an isotropic circular glow.
        if sigma > 1.0 && w >= 8 && h >= 8 {
            let t = ((sigma - 1.0) / 1.5).clamp(0.0, 1.0);
            let halo_weight = 0.24 * (t * t * (3.0 - 2.0 * t));
            if halo_weight > 0.004 {
                let (hw, hh) = downsample_2x_rgb_into(&self.linear_a, w, h, &mut self.halo);
                let halo_len = hw * hh * 3;
                let wide_scratch = &mut self.linear_b[..halo_len];
                let wide_sigma = (sigma * 1.25).clamp(1.25, 28.0);
                for radius in box_blur_radii_for_sigma(wide_sigma) {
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
                    halo_weight,
                    &mut self.halo_x_lut,
                );
            }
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

#[allow(
    clippy::too_many_arguments,
    reason = "upsampled halo blend threads primary/halo slices, dual dimensions, ramp weight, and reusable column LUT"
)]
fn blend_upsampled_halo(
    primary: &mut [f32],
    halo: &[f32],
    w: usize,
    h: usize,
    hw: usize,
    hh: usize,
    halo_weight: f32,
    x_lut: &mut Vec<(u32, u32, f32)>,
) {
    let halo_weight = halo_weight.clamp(0.0, 1.0);
    let primary_weight = 1.0 - halo_weight;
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
                dst_px[c] = dst_px[c] * primary_weight + sample * halo_weight;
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

/// Zero-mean triangular Interleaved Gradient Noise (IGN) dither in `[-0.42, +0.42]` LSB.
///
/// Produces a crisp blue-noise spatial spectrum without the 45° diagonal ridges of linear R2
/// sequences, eliminating 8-bit dark-gradient contouring without introducing blocky speckles when
/// the backdrop texture is upsampled onto the modal surface.
#[inline]
fn ign_triangular_dither(x: usize, y: usize) -> f32 {
    let xf = x as f32;
    let yf = y as f32;
    let n1 =
        fast_fract_nonneg(52.982_918 * fast_fract_nonneg(0.067_110_56 * xf + 0.005_837_15 * yf));
    let n2 = fast_fract_nonneg(
        52.982_918
            * fast_fract_nonneg(0.067_110_56 * (xf + 5.588_238) + 0.005_837_15 * (yf + 7.132_947)),
    );
    (n1 + n2 - 1.0) * 0.42
}

/// Fused vibrancy saturation boost, additive luminance equalization, and triangular IGN
/// anti-banding dither directly into a straight-BGRA8 pixel (`LIGHT` hoisted by const generic).
#[inline]
fn vibrant_srgb_to_bgra_pixel<const LIGHT: bool>(r: f32, g: f32, b: f32, dither: f32) -> [u8; 4] {
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    // Refined saturation boost: luminance-tapered in dark mode so near-black shadows never amplify
    // quantization noise or turn sparse terminal text into garish neon stripes; stronger in light
    // mode so delicate pastel colors remain softly visible through milky frosted glass.
    let sat = if LIGHT {
        1.48
    } else {
        1.0 + 0.16 * (y / 0.08).clamp(0.0, 1.0)
    };
    let r = (y + (r - y) * sat).clamp(0.0, 1.0);
    let g = (y + (g - y) * sat).clamp(0.0, 1.0);
    let b = (y + (b - y) * sat).clamp(0.0, 1.0);

    let target_y = if LIGHT {
        (0.10 + 0.88 * y).clamp(0.10, 0.99)
    } else {
        (0.014 + 0.88 * y).clamp(0.0, 0.84)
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
    let padded_w = w + 2;
    let src_stride = w * 3;
    let dst_stride = padded_w * 4;
    for y in 0..h {
        let src_row = &linear[y * src_stride..(y + 1) * src_stride];
        let dst_row = &mut bgra[(y + 1) * dst_stride..(y + 2) * dst_stride];
        let dst_pixels = dst_row.as_chunks_mut::<4>().0;

        for (x, (src_px, dst_px)) in src_row
            .as_chunks::<3>()
            .0
            .iter()
            .zip(dst_pixels[1..=w].iter_mut())
            .enumerate()
        {
            let dither = ign_triangular_dither(x, y);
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
    let padded_w = w + 2;
    let src_stride = w * 3;
    let dst_stride = padded_w * 4;
    for y in 0..h {
        let src_row = &rgb[y * src_stride..(y + 1) * src_stride];
        let dst_row = &mut bgra[(y + 1) * dst_stride..(y + 2) * dst_stride];
        let dst_pixels = dst_row.as_chunks_mut::<4>().0;

        for (x, (src_px, dst_px)) in src_row
            .as_chunks::<3>()
            .0
            .iter()
            .zip(dst_pixels[1..=w].iter_mut())
            .enumerate()
        {
            let dither = ign_triangular_dither(x, y);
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

fn gaussian_blur_horizontal(
    src: &[f32],
    dst: &mut [f32],
    w: usize,
    h: usize,
    weights: &[f32; MAX_EXACT_GAUSSIAN_RADIUS + 1],
    radius: usize,
) {
    let last_x = w - 1;
    let stride = w * 3;
    let w0 = weights[0];
    let has_interior = w > radius * 2;
    let mid_end = w.saturating_sub(radius);

    for y in 0..h {
        let row_start = y * stride;
        let src_px = src[row_start..row_start + stride].as_chunks::<3>().0;
        let dst_px = dst[row_start..row_start + stride].as_chunks_mut::<3>().0;

        if has_interior {
            for x in 0..radius {
                let c = src_px[x];
                let mut r = c[0] * w0;
                let mut g = c[1] * w0;
                let mut b = c[2] * w0;
                for (k, &wk) in weights.iter().enumerate().take(radius + 1).skip(1) {
                    let lo = src_px[x.saturating_sub(k)];
                    let hi = src_px[x + k];
                    r += (lo[0] + hi[0]) * wk;
                    g += (lo[1] + hi[1]) * wk;
                    b += (lo[2] + hi[2]) * wk;
                }
                dst_px[x] = [r, g, b];
            }
            for x in radius..mid_end {
                let c = src_px[x];
                let mut r = c[0] * w0;
                let mut g = c[1] * w0;
                let mut b = c[2] * w0;
                for (k, &wk) in weights.iter().enumerate().take(radius + 1).skip(1) {
                    let lo = src_px[x - k];
                    let hi = src_px[x + k];
                    r += (lo[0] + hi[0]) * wk;
                    g += (lo[1] + hi[1]) * wk;
                    b += (lo[2] + hi[2]) * wk;
                }
                dst_px[x] = [r, g, b];
            }
            for x in mid_end..w {
                let c = src_px[x];
                let mut r = c[0] * w0;
                let mut g = c[1] * w0;
                let mut b = c[2] * w0;
                for (k, &wk) in weights.iter().enumerate().take(radius + 1).skip(1) {
                    let lo = src_px[x - k];
                    let hi = src_px[(x + k).min(last_x)];
                    r += (lo[0] + hi[0]) * wk;
                    g += (lo[1] + hi[1]) * wk;
                    b += (lo[2] + hi[2]) * wk;
                }
                dst_px[x] = [r, g, b];
            }
        } else {
            for (x, out) in dst_px.iter_mut().enumerate() {
                let c = src_px[x];
                let mut r = c[0] * w0;
                let mut g = c[1] * w0;
                let mut b = c[2] * w0;
                for (k, &wk) in weights.iter().enumerate().take(radius + 1).skip(1) {
                    let lo = src_px[x.saturating_sub(k)];
                    let hi = src_px[(x + k).min(last_x)];
                    r += (lo[0] + hi[0]) * wk;
                    g += (lo[1] + hi[1]) * wk;
                    b += (lo[2] + hi[2]) * wk;
                }
                *out = [r, g, b];
            }
        }
    }
}

fn gaussian_blur_vertical(
    src: &[f32],
    dst: &mut [f32],
    w: usize,
    h: usize,
    weights: &[f32; MAX_EXACT_GAUSSIAN_RADIUS + 1],
    radius: usize,
) {
    let last_y = h - 1;
    let stride = w * 3;
    let w0 = weights[0];

    for y in 0..h {
        let out_row = &mut dst[y * stride..(y + 1) * stride];
        let center_row = &src[y * stride..(y + 1) * stride];
        for (out, &c) in out_row.iter_mut().zip(center_row) {
            *out = c * w0;
        }
        for (k, &wk) in weights.iter().enumerate().take(radius + 1).skip(1) {
            let lo_y = y.saturating_sub(k);
            let hi_y = (y + k).min(last_y);
            let lo_row = &src[lo_y * stride..(lo_y + 1) * stride];
            let hi_row = &src[hi_y * stride..(hi_y + 1) * stride];
            for ((out, &lo), &hi) in out_row.iter_mut().zip(lo_row).zip(hi_row) {
                *out += (lo + hi) * wk;
            }
        }
    }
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

fn build_frosted_grain_image(size_px: u32, is_light: bool) -> Arc<RenderImage> {
    let kernel = build_high_pass_grain_kernel();
    let mask = GRAIN_KERNEL_SIZE - 1;
    let dim = size_px as usize;
    let mut bgra = Vec::with_capacity(dim * dim * 4);
    let (pos_gain, pos_max, neg_gain, neg_max, neg_bgr): (f32, f32, f32, f32, [u8; 3]) = if is_light
    {
        // Silky warm-neutral etched glass micro-grain for light surfaces (avoids sooty black specks).
        (6.8, 7.0, 4.2, 4.0, [116, 112, 108])
    } else {
        // Subtle 1:1 physical-pixel frosted etching for dark surfaces.
        (5.8, 6.0, 4.0, 4.0, [0, 0, 0])
    };
    for y in 0..dim {
        let ky = (y & mask) * GRAIN_KERNEL_SIZE;
        for x in 0..dim {
            let v = kernel[ky + (x & mask)];
            if v >= 0.0 {
                let a = f32_to_u8_clamped((v * pos_gain).round().clamp(0.0, pos_max));
                bgra.extend_from_slice(&[255, 255, 255, a]);
            } else {
                let a = f32_to_u8_clamped((-v * neg_gain).round().clamp(0.0, neg_max));
                bgra.extend_from_slice(&[neg_bgr[0], neg_bgr[1], neg_bgr[2], a]);
            }
        }
    }
    let rgba_buf = RgbaImage::from_raw(size_px, size_px, bgra)
        .expect("frosted grain dimensions match buffer size");
    Arc::new(RenderImage::new(smallvec![Frame::new(rgba_buf)]))
}

/// Returns the cached `256×256` (256 KiB) seamless high-pass frosted micro-grain texture for the
/// dark tone (used as the default shared grain texture).
fn frosted_grain_image() -> Arc<RenderImage> {
    static DARK_GRAIN: OnceLock<Arc<RenderImage>> = OnceLock::new();
    Arc::clone(DARK_GRAIN.get_or_init(|| build_frosted_grain_image(FROSTED_GRAIN_SIZE, false)))
}

/// Returns the tone-calibrated `256×256` seamless high-pass frosted micro-grain texture (each
/// tone lazily initialized on first use).
fn frosted_grain_image_for_tone(is_light: bool) -> Arc<RenderImage> {
    if is_light {
        static LIGHT_GRAIN: OnceLock<Arc<RenderImage>> = OnceLock::new();
        Arc::clone(LIGHT_GRAIN.get_or_init(|| build_frosted_grain_image(FROSTED_GRAIN_SIZE, true)))
    } else {
        frosted_grain_image()
    }
}

/// Partitions a `total_len` logical-pixel axis into non-overlapping `(offset, span_len)` tiles
/// backed by a periodic `tile_len = 2 * period_len` texture such that:
///
/// 1. Every tile starts on an exact integer multiple of `period_len` (zero tiling seams!).
/// 2. Every tile has `span_len <= tile_len` (zero magnification / blurry grain stretching!).
/// 3. Every tile has `span_len >= total_len.min(period_len)` (never produces slivers smaller than
///    rounded corner radii at the trailing edge!).
fn compute_grain_tile_spans(
    total_len: f32,
    tile_len: f32,
    period_len: f32,
) -> SmallVec<[(f32, f32); 8]> {
    let mut spans = SmallVec::new();
    if !total_len.is_finite() || total_len <= 0.0 || !tile_len.is_finite() || tile_len <= 0.0 {
        return spans;
    }
    let period = if period_len.is_finite() && period_len > 0.0 {
        period_len.min(tile_len * 0.5)
    } else {
        tile_len * 0.5
    };
    let mut offset = 0.0f32;
    let mut remaining = total_len;
    let split_threshold = tile_len + period;
    // Bounded integer step count avoids float loop-condition precision drift.
    let max_steps = f32_to_usize_nonneg((total_len / period).ceil()).saturating_add(2);
    for _ in 0..max_steps {
        if remaining <= tile_len + 1e-3 {
            break;
        }
        if remaining >= split_threshold - 1e-3 {
            spans.push((offset, tile_len));
            offset += tile_len;
            remaining -= tile_len;
        } else {
            // Remaining is in (tile_len, tile_len + period): emit one `period`-wide span first so
            // the final trailing span has width in (period, tile_len], preserving corner radii and
            // exact period alignment simultaneously.
            spans.push((offset, period));
            offset += period;
            remaining -= period;
            break;
        }
    }
    if remaining > 1e-3 {
        spans.push((offset, remaining));
    }
    spans
}

/// Paints the seamless `256×256` frosted micro-grain texture tiled at exact 1:1 physical pixel
/// pitch across `bounds`, preserving rounded corners only on outer corner tiles.
fn paint_frosted_grain_tiled(
    bounds: Bounds<Pixels>,
    radii: Corners<Pixels>,
    is_light: bool,
    window: &mut Window,
) {
    let grain = frosted_grain_image_for_tone(is_light);
    // Clamp HiDPI divisor to [1.0, 2.0] so 2× Retina displays render crisp 1:1 physical-pixel
    // etched grain while keeping quad counts compact even on ultra-high-DPI monitors.
    let scale = window.scale_factor().clamp(1.0, 2.0);
    let max_radius = f32::from(radii.top_left)
        .max(f32::from(radii.top_right))
        .max(f32::from(radii.bottom_left))
        .max(f32::from(radii.bottom_right));
    let mut tile_len = FROSTED_GRAIN_SIZE as f32 / scale;
    let mut period_len = GRAIN_KERNEL_SIZE as f32 / scale;
    // Guarantee `period_len >= 2 * max_radius` when very large corner radii are requested so corner
    // tiles never clamp the modal's corner SDF.
    if max_radius * 2.0 > period_len {
        let min_period = (max_radius * 2.0).min(GRAIN_KERNEL_SIZE as f32);
        period_len = min_period;
        tile_len = min_period * 2.0;
    }

    let total_w = f32::from(bounds.size.width);
    let total_h = f32::from(bounds.size.height);
    let x_spans = compute_grain_tile_spans(total_w, tile_len, period_len);
    let y_spans = compute_grain_tile_spans(total_h, tile_len, period_len);
    let last_xi = x_spans.len().saturating_sub(1);
    let last_yi = y_spans.len().saturating_sub(1);
    let img_sz = size(px(tile_len), px(tile_len));

    for (yi, &(dy, th)) in y_spans.iter().enumerate() {
        let is_top = yi == 0;
        let is_bot = yi == last_yi;
        for (xi, &(dx, tw)) in x_spans.iter().enumerate() {
            let is_left = xi == 0;
            let is_right = xi == last_xi;
            let tile_origin = point(bounds.origin.x + px(dx), bounds.origin.y + px(dy));
            let tile_bounds = Bounds::new(tile_origin, size(px(tw), px(th)));
            let image_bounds = Bounds::new(tile_origin, img_sz);
            let tile_radii = Corners {
                top_left: if is_top && is_left {
                    radii.top_left
                } else {
                    px(0.0)
                },
                top_right: if is_top && is_right {
                    radii.top_right
                } else {
                    px(0.0)
                },
                bottom_right: if is_bot && is_right {
                    radii.bottom_right
                } else {
                    px(0.0)
                },
                bottom_left: if is_bot && is_left {
                    radii.bottom_left
                } else {
                    px(0.0)
                },
            };
            let _ = window.paint_image(
                tile_bounds,
                image_bounds,
                tile_radii,
                Arc::clone(&grain),
                0,
                false,
            );
        }
    }
}

/// Non-interactive GPUI element painting frosted acrylic blur, calibrated sRGB tint gradient,
/// 1:1 physical-pixel tiled `256×256` frosted micro-grain (floating surfaces in `Full` tier), and
/// crisp non-blurred machined specular glass bevels inside its parent bounds.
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
        if self.theme.high_contrast || !self.theme.acrylic_blur || policy.effective_reduced_motion {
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
                inset_shadow_count: 2,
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

                // Flat tier (LowEnd / Minimal / Off / High Contrast / Reduced Motion): single fast
                // opaque-safe solid quad fill, zero image sampling, zero gradient shader, zero
                // grain, zero inset shadows.
                if plan.paints_solid_fill {
                    let solid = self.base_color.alpha(if self.theme.high_contrast {
                        1.0
                    } else {
                        self.base_color.a.max(0.98)
                    });
                    window.paint_quad(fill(bounds, solid).corner_radii(radii));
                    return;
                }

                // 1) Cropped real-time blurred & vibrancy-equalized workspace snapshot.
                if plan.paints_blur_image
                    && let Some((img, viewport_bounds)) = cached
                {
                    let _ = window.paint_image(bounds, viewport_bounds, radii, img, 0, false);
                }

                // 2) Calibrated sRGB frosted luminosity tint gradient (avoids per-pixel Oklab pow()).
                if plan.paints_gradient {
                    let base_a = self.base_color.a.clamp(0.40, 1.0);
                    let chrome_a = self.theme.surface.a.clamp(0.40, 1.0);
                    let (top_a, bot_a) = if plan.paints_blur_image {
                        match (self.theme.is_light, is_modal) {
                            (false, true) => (
                                (chrome_a * 0.75).clamp(0.58, 0.82),
                                (chrome_a * 0.84).clamp(0.68, 0.88),
                            ),
                            (false, false) => (
                                (chrome_a * 0.68).clamp(0.50, 0.76),
                                (chrome_a * 0.78).clamp(0.60, 0.84),
                            ),
                            (true, true) => (
                                (chrome_a * 0.70).clamp(0.54, 0.80),
                                (chrome_a * 0.78).clamp(0.62, 0.86),
                            ),
                            (true, false) => (
                                (chrome_a * 0.64).clamp(0.48, 0.76),
                                (chrome_a * 0.72).clamp(0.56, 0.82),
                            ),
                        }
                    } else {
                        (base_a, base_a)
                    };
                    let (lift, settle) = if self.theme.is_light {
                        (0.018, 0.006)
                    } else {
                        (0.024, 0.008)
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

                // 3) Crisp 1:1 physical-pixel tiled 256×256 seamless frosted micro-grain (Full tier).
                if plan.paints_grain {
                    paint_frosted_grain_tiled(bounds, radii, self.theme.is_light, window);
                }

                // 4) Machined non-blurred (`blur_radius = 0`) specular glass bevels (Full tier only):
                //    curved 1px top catchlight + 1px inner luminous glass perimeter rim.
                if plan.inset_shadow_count > 0
                    && bounds.size.width > px(4.0)
                    && bounds.size.height > px(4.0)
                {
                    let bevels = [
                        BoxShadow {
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
                        },
                        BoxShadow {
                            color: white_ink.alpha(if self.theme.is_light { 0.48 } else { 0.065 }),
                            offset: point(px(0.0), px(0.0)),
                            blur_radius: px(0.0),
                            spread_radius: px(1.0),
                            inset: true,
                        },
                    ];
                    let count = plan.inset_shadow_count.min(bevels.len());
                    window.paint_inset_shadows(bounds, radii, &bevels[..count]);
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
        assert_eq!(full_plan.inset_shadow_count, 2);

        // Reduced motion always forces Flat even if caller explicitly requested Full.
        let explicit_full =
            AcrylicBackdrop::new(AcrylicSurfaceKind::FloatingModal, theme.modal_bg, &theme)
                .quality_tier(BackdropQualityTier::Full);
        assert_eq!(
            explicit_full.resolved_quality_tier(&MotionPolicy::instant()),
            BackdropQualityTier::Flat
        );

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
        let exact_srgb_to_linear = |u: f32| -> f32 {
            if u <= 0.04045 {
                u / 12.92
            } else {
                ((u + 0.055) / 1.055).powf(2.4)
            }
        };
        let exact_linear_to_srgb = |v: f32| -> f32 {
            if v <= 0.003_130_8 {
                v * 12.92
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            }
        };

        for i in 0..=255u8 {
            let norm = f32::from(i) / 255.0;
            let expected_lin = exact_srgb_to_linear(norm);
            let actual_lin = SRGB_TO_LINEAR_LUT[usize::from(i)];
            assert!(
                (actual_lin - expected_lin).abs() < 1e-6,
                "SRGB_TO_LINEAR_LUT mismatch at {i}: actual={actual_lin} expected={expected_lin}"
            );
            assert!(
                (SRGB_UNIT_LUT[usize::from(i)] - norm).abs() < 1e-6,
                "SRGB_UNIT_LUT mismatch at {i}"
            );
            // Exact 0-error 8-bit round-trip across every sRGB code value.
            let rt = f32_to_u8_clamped(linear_to_srgb_unit(actual_lin) * 255.0 + 0.5);
            assert_eq!(rt, i, "sRGB->linear->sRGB round-trip drifted at {i}");
        }

        assert_eq!(linear_to_srgb_unit(-0.5), 0.0);
        assert_eq!(linear_to_srgb_unit(0.0), 0.0);
        assert_eq!(linear_to_srgb_unit(f32::NAN), 0.0);
        assert!((linear_to_srgb_unit(1.0) - 1.0).abs() < 1e-4);
        assert!((linear_to_srgb_unit(1.5) - 1.0).abs() < 1e-4);

        // Dense verification across both dark shadow linear toe and full [0, 1] curve.
        for step in 0..=2000usize {
            let v_fine = (step as f32 / 2000.0) * FINE_LIMIT;
            let err_fine =
                (linear_to_srgb_unit(v_fine) - exact_linear_to_srgb(v_fine)).abs() * 255.0;
            assert!(
                err_fine <= 0.05,
                "fine sRGB OETF error too high at v={v_fine}: {err_fine} LSB"
            );

            let v_full = step as f32 / 2000.0;
            let err_full =
                (linear_to_srgb_unit(v_full) - exact_linear_to_srgb(v_full)).abs() * 255.0;
            assert!(
                err_full <= 0.05,
                "full sRGB OETF error too high at v={v_full}: {err_full} LSB"
            );
        }

        // Verify dark blur tails no longer suffer gamma-2.0 sqrt 2.5x inflation.
        assert!(linear_to_srgb_unit(0.001) < 0.015);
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

    #[test]
    fn exact_gaussian_and_four_pass_kovesi_invariants_and_continuity() {
        // Exact 1D Gaussian kernel must sum to 1.0 and be strictly decreasing away from center.
        for sigma in [0.5f32, 1.0, 1.75, 2.5, EXACT_GAUSSIAN_MAX_SIGMA] {
            let (weights, r) = gaussian_half_kernel_1d(sigma);
            assert!((1..=MAX_EXACT_GAUSSIAN_RADIUS).contains(&r));
            let total = weights[0] + 2.0 * weights[1..=r].iter().sum::<f32>();
            assert!(
                (total - 1.0).abs() < 1e-5,
                "kernel sum={total} for sigma={sigma}"
            );
            for k in 1..=r {
                assert!(
                    weights[k] < weights[k - 1],
                    "non-monotonic kernel at sigma={sigma} k={k}"
                );
            }
        }

        // 4-pass Kovesi radii must be nonzero and monotonically non-decreasing in variance.
        let mut prev_var = 0usize;
        for step in 1..=80 {
            let sigma = step as f32 * 0.5;
            let radii = box_blur_radii_4_for_sigma(sigma);
            assert!(radii.iter().any(|&r| r > 0));
            let var_sum: usize = radii.iter().map(|&r| r * (r + 1)).sum();
            assert!(
                var_sum >= prev_var,
                "non-monotonic 4-pass variance at sigma={sigma}: {var_sum} < {prev_var}"
            );
            prev_var = var_sum;
        }

        // Continuity across the sigma == 3.5 exact-Gaussian -> 4-pass Kovesi handoff on a step edge.
        let w = 48u32;
        let h = 16u32;
        let mut step = vec![0u8; (w * h * 3) as usize];
        fill_rgb_rect(
            &mut step,
            w as usize,
            h as usize,
            24,
            0,
            48,
            16,
            [240, 240, 240],
        );
        let below = build_blurred_backdrop_image(w, h, &step, 3.6, 1.0).unwrap();
        let above = build_blurred_backdrop_image(w, h, &step, 3.7, 1.0).unwrap();
        let b_bytes = below.as_bytes(0).unwrap();
        let a_bytes = above.as_bytes(0).unwrap();
        let mut max_diff = 0i16;
        for (bp, ap) in b_bytes
            .as_chunks::<4>()
            .0
            .iter()
            .zip(a_bytes.as_chunks::<4>().0)
        {
            max_diff = max_diff.max((i16::from(bp[0]) - i16::from(ap[0])).abs());
        }
        assert!(
            max_diff <= 6,
            "discontinuity across exact-Gaussian -> 4-pass handoff: max_diff={max_diff}"
        );
    }

    #[test]
    fn blend_rgb_rect_aa_conserves_shift_invariant_radiant_energy() {
        let w = 32usize;
        let h = 12usize;
        let fg = [60u8, 220, 110];
        let mut energies = Vec::new();
        // Shift a 1.6x1.6 sub-pixel glyph box across 5 fractional offsets; total integrated linear
        // radiant energy must stay invariant (zero spatial moire / aliasing).
        for step in 0..5 {
            let frac = step as f32 * 0.2;
            let mut rgb = vec![0u8; w * h * 3];
            blend_rgb_rect_aa(
                &mut rgb,
                w,
                h,
                10.0 + frac,
                4.0 + frac,
                11.6 + frac,
                5.6 + frac,
                fg,
                0.35,
            );
            let total_g_lin: f32 = rgb
                .as_chunks::<3>()
                .0
                .iter()
                .map(|px| SRGB_TO_LINEAR_LUT[usize::from(px[1])])
                .sum();
            energies.push(total_g_lin);
        }
        let expected = 1.6 * 1.6 * 0.35 * SRGB_TO_LINEAR_LUT[usize::from(fg[1])];
        for (idx, &e) in energies.iter().enumerate() {
            let rel_err = (e - expected).abs() / expected;
            assert!(
                rel_err < 0.03,
                "shift {idx} energy drift too high: actual={e} expected={expected} (rel_err={rel_err})"
            );
        }
    }

    #[test]
    fn compute_grain_tile_spans_never_stretches_or_creates_corner_slivers() {
        for scale in [1.0f32, 1.25, 1.5, 2.0] {
            let tile_len = FROSTED_GRAIN_SIZE as f32 / scale;
            let period_len = GRAIN_KERNEL_SIZE as f32 / scale;
            for total_int in [
                12u32, 64, 128, 129, 255, 256, 257, 320, 383, 384, 512, 513, 620, 772, 820, 1440,
            ] {
                let total = total_int as f32;
                let spans = compute_grain_tile_spans(total, tile_len, period_len);
                assert!(
                    !spans.is_empty(),
                    "empty spans for total={total} scale={scale}"
                );
                let mut cursor = 0.0f32;
                let min_expected = total.min(period_len) - 0.05;
                for &(offset, len) in &spans {
                    assert!(
                        (offset - cursor).abs() < 1e-2,
                        "gap/overlap at offset={offset} cursor={cursor} (total={total}, scale={scale})"
                    );
                    // Every span starts on an exact integer multiple of `period_len` (zero seams).
                    let periods = offset / period_len;
                    assert!(
                        (periods - periods.round()).abs() < 1e-3,
                        "unaligned tile start offset={offset} period={period_len}"
                    );
                    // Never stretches above 1:1 physical pixel tile size.
                    assert!(
                        len <= tile_len + 1e-2,
                        "tile stretched: len={len} > tile_len={tile_len}"
                    );
                    // Never produces narrow corner slivers smaller than `min(total, period_len)`.
                    assert!(
                        len >= min_expected,
                        "tile sliver: len={len} < {min_expected} (total={total}, scale={scale})"
                    );
                    cursor += len;
                }
                assert!(
                    (cursor - total).abs() < 1e-2,
                    "spans sum {cursor} != total {total}"
                );
            }
        }
    }

    #[test]
    fn tone_calibrated_frosted_grain_respects_vram_and_light_warmth() {
        let dark = frosted_grain_image_for_tone(false);
        let light = frosted_grain_image_for_tone(true);
        assert_ne!(dark.id, light.id);
        let light_bytes = light.as_bytes(0).unwrap();
        assert!(light_bytes.len() <= 256 * 1024);
        let mut saw_warm_neg = false;
        for px_bgra in light_bytes.as_chunks::<4>().0 {
            assert!(
                px_bgra[3] <= 8,
                "light grain alpha {} exceeded cap 8",
                px_bgra[3]
            );
            if px_bgra[2] < 255 {
                // Light-mode negative grain must be warm slate, never harsh pure black [0, 0, 0].
                assert!(px_bgra[0] > 80 && px_bgra[1] > 80 && px_bgra[2] > 80);
                saw_warm_neg = true;
            }
        }
        assert!(saw_warm_neg);
    }

    #[test]
    fn vibrant_dark_blur_keeps_near_black_clean_and_gradient_smooth() {
        // Gentle dark gradient typical of an obsidian terminal behind the settings panel.
        let w = 128u32;
        let h = 64u32;
        let mut rgb = vec![0u8; (w * h * 3) as usize];
        fill_rgb_vertical_gradient(
            &mut rgb,
            w as usize,
            h as usize,
            0,
            0,
            w as usize,
            h as usize,
            [11, 14, 21],
            [24, 34, 44],
        );
        // Paint a single delicate green row (simulating thin `+++++` terminal text).
        blend_rgb_rect_aa(
            &mut rgb,
            w as usize,
            h as usize,
            0.0,
            20.0,
            w as f32,
            23.0,
            [63, 185, 80],
            0.18,
        );

        let blurred = build_vibrant_backdrop_image_padded(w, h, &rgb, 24.0, 2.0, false).unwrap();
        let pw = (w + 2) as usize;
        let bytes = blurred.as_bytes(0).unwrap();

        // Far from the green line (y = 58), green must stay calm & dark (no 2.5x sqrt shadow bloat
        // or 1.42x neon green saturation spill).
        let far_i = (58 * pw + 64) * 4;
        let far_g = bytes[far_i + 1];
        assert!(
            far_g <= 48,
            "far dark background overly lifted/green-tinted: g={far_g}"
        );

        // Adjacent pixels along a vertical slice across the blur glow must transition smoothly
        // with no blocky jumps.
        let mut max_step = 0i16;
        for y in 2..(h as usize) {
            let prev = i16::from(bytes[((y - 1) * pw + 64) * 4 + 1]);
            let cur = i16::from(bytes[(y * pw + 64) * 4 + 1]);
            max_step = max_step.max((cur - prev).abs());
        }
        assert!(
            max_step <= 8,
            "blocky vertical banding detected in blurred dark glow: max_step={max_step}"
        );
    }

    #[test]
    fn high_res_backdrop_blur_completes_within_interactive_performance_bound() {
        let w = 640u32;
        let h = 400u32;
        let mut scratch = AcrylicBlurScratch::new();
        {
            let rgb = scratch.prepare_rgb(w, h).unwrap();
            fill_rgb_vertical_gradient(
                rgb,
                w as usize,
                h as usize,
                0,
                0,
                w as usize,
                h as usize,
                [12, 16, 24],
                [22, 28, 38],
            );
            blend_rgb_rect_aa(
                rgb,
                w as usize,
                h as usize,
                20.0,
                40.0,
                600.0,
                52.0,
                [63, 185, 80],
                0.22,
            );
        }
        // Warm up scratch buffers once, then verify steady-state latency stays fast even in debug.
        let _ = scratch
            .build_vibrant_from_rgb_padded(24.0, 2.0, false)
            .unwrap();
        let t0 = std::time::Instant::now();
        let img = scratch
            .build_vibrant_from_rgb_padded(24.0, 2.0, false)
            .unwrap();
        let elapsed = t0.elapsed();
        assert_eq!(img.size(0), size(642.into(), 402.into()));
        // Generous ceiling for unoptimized debug CI runners (< 1.5s; release runs in ~2-4ms).
        assert!(
            elapsed < std::time::Duration::from_millis(1500),
            "640x400 blur exceeded debug safety bound: {elapsed:?}"
        );
    }
}
