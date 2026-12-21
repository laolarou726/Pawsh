//! Real-time in-app frosted acrylic backdrop blur and luminosity sheen.
//!
//! GPUI 0.3's `WindowBackgroundAppearance::Blurred` blurs content *behind* the OS window via the
//! platform compositor, while offering no in-scene `backdrop-filter: blur()`. [`AcrylicBackdrop`]
//! fills that gap for in-app floating modals, popovers, menus, tooltips, toasts, and docked
//! panels:
//!
//! - Floating surfaces sample a downsampled, edge-padded Gaussian-blurred snapshot of the live
//!   workspace stored per-window in [`WindowBackdropBlurMap`], clipped to the surface's rounded
//!   corners via GPUI's SDF `paint_image` path, then layer a frosted tint gradient, clean top
//!   luminosity sheen, and specular top rim.
//! - Docked panels and flat cards skip the opaque workspace snapshot so OS DWM Acrylic /
//!   macOS Vibrancy continues shining through cleanly, while still receiving a subtle
//!   height-constrained top luminosity sheen.

use crate::tokens::ComponentTheme;
use gpui::{
    App, Bounds, Corners, Edges, Element, ElementId, Global, GlobalElementId, Hsla,
    InspectorElementId, LayoutId, Pixels, Position, RenderImage, Style, Window, fill,
    linear_color_stop, linear_gradient, px, size,
};
use image::{Frame, RgbaImage};
use smallvec::smallvec;
use std::collections::HashMap;
use std::panic::Location;
use std::sync::{Arc, OnceLock};

const NOISE_TEXTURE_SIZE: u32 = 384;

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
    let s = sigma.clamp(0.5, 24.0);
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

    let mut src: Vec<f32> = Vec::with_capacity(expected_len);
    for &channel in rgb_pixels {
        src.push(f32::from(channel));
    }

    if blur_radius_px.is_finite() && blur_radius_px > 0.5 {
        let scale = if downscale_factor.is_finite() && downscale_factor > 1.0 {
            downscale_factor
        } else {
            1.0
        };
        let sigma = (blur_radius_px / scale) * 0.65;
        let mut scratch = vec![0.0f32; expected_len];
        for radius in box_blur_radii_for_sigma(sigma) {
            if radius > 0 {
                box_blur_horizontal(&src, &mut scratch, w, h, radius);
                box_blur_vertical(&scratch, &mut src, w, h, radius);
            }
        }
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

    for x in 0..w {
        let col_base = x * 3;
        let mut sum_r = src[col_base] * (radius as f32 + 1.0);
        let mut sum_g = src[col_base + 1] * (radius as f32 + 1.0);
        let mut sum_b = src[col_base + 2] * (radius as f32 + 1.0);
        for dy in 1..=radius {
            let sy = dy.min(last_y);
            let idx = sy * stride + col_base;
            sum_r += src[idx];
            sum_g += src[idx + 1];
            sum_b += src[idx + 2];
        }

        for y in 0..h {
            let out_idx = y * stride + col_base;
            dst[out_idx] = sum_r * inv;
            dst[out_idx + 1] = sum_g * inv;
            dst[out_idx + 2] = sum_b * inv;

            let add_y = (y + radius + 1).min(last_y);
            let sub_y = y.saturating_sub(radius);
            let add_idx = add_y * stride + col_base;
            let sub_idx = sub_y * stride + col_base;
            sum_r += src[add_idx] - src[sub_idx];
            sum_g += src[add_idx + 1] - src[sub_idx + 1];
            sum_b += src[add_idx + 2] - src[sub_idx + 2];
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

/// Non-interactive GPUI element painting frosted acrylic blur, luminosity tint gradient,
/// and top specular sheen/rim inside its parent's bounds.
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

        let radii = self.corner_radii;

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

                // 1) Cropped real-time blurred in-app workspace snapshot aligned to window space.
                if let Some((img, viewport_bounds)) = cached {
                    let _ = window.paint_image(bounds, viewport_bounds, radii, img, 0, false);
                }

                // 2) Vertical frosted luminosity tint gradient scaling smoothly with chrome opacity.
                let base_a = self.base_color.a.clamp(0.40, 1.0);
                let chrome_a = self.theme.surface.a.clamp(0.40, 1.0);
                let (top_a, bot_a) = if has_blur_image {
                    if is_modal {
                        (
                            (chrome_a * 0.84).clamp(0.66, 0.90),
                            (chrome_a * 0.90).clamp(0.74, 0.94),
                        )
                    } else {
                        (
                            (chrome_a * 0.78).clamp(0.60, 0.86),
                            (chrome_a * 0.86).clamp(0.68, 0.90),
                        )
                    }
                } else {
                    (base_a, base_a)
                };
                let lift = if self.theme.is_light { 0.02 } else { 0.03 };
                let top_tint = Hsla {
                    l: (self.base_color.l + lift).min(1.0),
                    a: top_a,
                    ..self.base_color
                };
                let bot_tint = Hsla {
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
                        ),
                    )
                    .corner_radii(radii),
                );

                // 3) Soft top inner luminosity sheen (fade white -> same RGB alpha 0 to avoid grey mud).
                let sheen_h = px(28.0).min(bounds.size.height);
                if sheen_h > px(1.0) {
                    let sheen_top = Hsla {
                        h: 0.0,
                        s: 0.0,
                        l: 1.0,
                        a: if self.theme.is_light { 0.20 } else { 0.04 },
                    };
                    let sheen_bounds = Bounds::new(bounds.origin, size(bounds.size.width, sheen_h));
                    let sheen_radii = Corners {
                        top_left: radii.top_left,
                        top_right: radii.top_right,
                        bottom_right: px(0.0),
                        bottom_left: px(0.0),
                    };
                    window.paint_quad(
                        fill(
                            sheen_bounds,
                            linear_gradient(
                                180.0,
                                linear_color_stop(sheen_top, 0.0),
                                linear_color_stop(sheen_top.alpha(0.0), 1.0),
                            ),
                        )
                        .corner_radii(sheen_radii),
                    );
                }

                // 4) Crisp 1px top specular rim.
                if bounds.size.width > px(8.0) && bounds.size.height > px(4.0) {
                    let rim_inset = radii.top_left.min(bounds.size.width * 0.25);
                    let rim_bounds = Bounds::new(
                        gpui::point(bounds.origin.x + rim_inset, bounds.origin.y),
                        size(
                            (bounds.size.width
                                - rim_inset
                                - radii.top_right.min(bounds.size.width * 0.25))
                            .max(px(0.0)),
                            px(1.0),
                        ),
                    );
                    window.paint_quad(fill(rim_bounds, self.theme.specular_rim));
                }
            }
            AcrylicSurfaceKind::DockedPanel | AcrylicSurfaceKind::CardSurface => {
                // Keep OS DWM Acrylic / macOS Vibrancy visible through docked panels & cards;
                // add only a height-constrained top luminosity sheen so the remaining surface
                // avoids full-height zero-alpha gradient dithering and stretched noise artifacts.
                let is_card = self.kind == AcrylicSurfaceKind::CardSurface;
                let max_h = if is_card { px(20.0) } else { px(24.0) };
                let sheen_h = max_h.min(bounds.size.height);
                if sheen_h > px(1.0) {
                    let sheen_top = Hsla {
                        h: 0.0,
                        s: 0.0,
                        l: 1.0,
                        a: match (self.theme.is_light, is_card) {
                            (true, false) => 0.16,
                            (true, true) => 0.12,
                            (false, false) => 0.03,
                            (false, true) => 0.025,
                        },
                    };
                    let sheen_bounds = Bounds::new(bounds.origin, size(bounds.size.width, sheen_h));
                    let sheen_radii = Corners {
                        top_left: radii.top_left,
                        top_right: radii.top_right,
                        bottom_right: px(0.0),
                        bottom_left: px(0.0),
                    };
                    window.paint_quad(
                        fill(
                            sheen_bounds,
                            linear_gradient(
                                180.0,
                                linear_color_stop(sheen_top, 0.0),
                                linear_color_stop(sheen_top.alpha(0.0), 1.0),
                            ),
                        )
                        .corner_radii(sheen_radii),
                    );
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
        let vp = Bounds::new(gpui::point(px(0.0), px(0.0)), size(px(320.0), px(240.0)));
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
}
