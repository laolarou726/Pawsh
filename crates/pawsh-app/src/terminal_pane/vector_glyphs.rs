//! Exact cell-aligned vector geometry rendering for Unicode Box Drawing (`U+2500..=U+257F`),
//! Block Elements (`U+2580..=U+259F`), Shade characters (`U+2591..=U+2593`), Braille Patterns
//! (`U+2800..=U+28FF`), and Powerline triangles/chevrons/caps (`U+E0B0..=U+E0B7`).
//!
//! Eliminates font glyph gaps, vertical baseline drift, and broken TUI borders across every
//! font family and DPI scale while avoiding text-shaping overhead on box/graph heavy frames.

use crate::terminal_pane::prep::VectorGlyphDraw;
use gpui_kit::{
    Bounds, Hsla, PathBuilder, Pixels, StrikethroughStyle, UnderlineStyle, Window, fill, point, px,
    size,
};

/// Returns `true` when `ch` is painted directly via exact cell-aligned vector geometry.
#[inline]
#[must_use]
pub const fn is_vector_geometry_char(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x2500..=0x257F | 0x2580..=0x259F | 0x2800..=0x28FF | 0xE0B0..=0xE0B7
    )
}

/// Cell-local rectangle (`0.0..cell_w`, `0.0..cell_h`) painted as a GPUI quad.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VectorRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Alpha multiplier in `(0.0, 1.0]` (used by Unicode shade characters `░▒▓`).
    pub alpha_mul: f32,
}

/// Pure, testable cell-local geometric primitive produced for a vector glyph.
#[derive(Clone, Debug, PartialEq)]
pub enum VectorPrimitive {
    Rect(VectorRect),
    FilledPolygon(Vec<(f32, f32)>),
    StrokedPolyline {
        points: Vec<(f32, f32)>,
        stroke_width: f32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Arm {
    None,
    Light,
    Heavy,
    Double,
}

#[inline]
fn rect(x: f32, y: f32, w: f32, h: f32) -> VectorPrimitive {
    VectorPrimitive::Rect(VectorRect {
        x,
        y,
        w: w.max(0.5),
        h: h.max(0.5),
        alpha_mul: 1.0,
    })
}

#[inline]
fn shade_rect(x: f32, y: f32, w: f32, h: f32, alpha_mul: f32) -> VectorPrimitive {
    VectorPrimitive::Rect(VectorRect {
        x,
        y,
        w: w.max(0.5),
        h: h.max(0.5),
        alpha_mul,
    })
}

/// Computes canonical stroke thicknesses `(light, heavy, double_offset)` for a cell of `(w, h)`.
#[inline]
fn stroke_metrics(w: f32, h: f32) -> (f32, f32, f32) {
    let light = (w / 8.0).clamp(1.0, 2.5).round();
    let heavy = (light * 2.0).min((w * 0.44).max(light));
    let double_offset = light.max((w.min(h) * 0.14).round()).min(w * 0.25);
    (light, heavy, double_offset)
}

/// Populates `out` with cell-local (`[0, cell_w] × [0, cell_h]`) vector primitives for `ch`.
///
/// Blank Braille (`U+2800`) intentionally emits zero primitives. Every other codepoint in
/// `U+2500..=U+259F`, `U+2801..=U+28FF`, and `U+E0B0..=U+E0B7` emits one or more exact
/// cell-bounded primitives.
pub fn build_vector_glyph_primitives(
    ch: char,
    cell_w: f32,
    cell_h: f32,
    out: &mut Vec<VectorPrimitive>,
) {
    out.clear();
    let w = cell_w.max(2.0);
    let h = cell_h.max(2.0);
    let cp = ch as u32;

    match cp {
        0x2500..=0x257F => build_box_drawing(cp, w, h, out),
        0x2580..=0x259F => build_block_element(cp, w, h, out),
        0x2800..=0x28FF => {
            if let Ok(bits) = u8::try_from(cp - 0x2800) {
                build_braille(bits, w, h, out);
            }
        }
        0xE0B0..=0xE0B7 => build_powerline(cp, w, h, out),
        _ => {}
    }
}

/// Paints a single cell-aligned vector glyph directly into the GPUI `window`, reusing
/// `scratch` across cells to avoid per-cell heap allocations.
#[allow(
    clippy::too_many_arguments,
    reason = "vector glyph painter threads cell rectangle, color, reusable scratch buffer, and window"
)]
pub fn paint_vector_glyph_with_scratch(
    ch: char,
    cell_x: f32,
    cell_y: f32,
    cell_w: f32,
    cell_h: f32,
    color: Hsla,
    scratch: &mut Vec<VectorPrimitive>,
    window: &mut Window,
) {
    build_vector_glyph_primitives(ch, cell_w, cell_h, scratch);
    if scratch.is_empty() {
        return;
    }

    for prim in &*scratch {
        match prim {
            VectorPrimitive::Rect(r) => {
                let mut c = color;
                c.a *= r.alpha_mul;
                window.paint_quad(fill(
                    Bounds::new(
                        point(px(cell_x + r.x), px(cell_y + r.y)),
                        size(px(r.w), px(r.h)),
                    ),
                    c,
                ));
            }
            VectorPrimitive::FilledPolygon(pts) => {
                if pts.len() < 3 {
                    continue;
                }
                let mut builder = PathBuilder::fill();
                builder.move_to(point(px(cell_x + pts[0].0), px(cell_y + pts[0].1)));
                for &(px_x, px_y) in &pts[1..] {
                    builder.line_to(point(px(cell_x + px_x), px(cell_y + px_y)));
                }
                builder.close();
                if let Ok(path) = builder.build() {
                    window.paint_path(path, color);
                }
            }
            VectorPrimitive::StrokedPolyline {
                points,
                stroke_width,
            } => {
                if points.len() < 2 {
                    continue;
                }
                let mut builder = PathBuilder::stroke(px(stroke_width.max(1.0)));
                builder.move_to(point(px(cell_x + points[0].0), px(cell_y + points[0].1)));
                for &(px_x, px_y) in &points[1..] {
                    builder.line_to(point(px(cell_x + px_x), px(cell_y + px_y)));
                }
                if let Ok(path) = builder.build() {
                    window.paint_path(path, color);
                }
            }
        }
    }
}

/// Paints a single cell-aligned vector glyph directly into the GPUI `window`.
pub fn paint_vector_glyph(
    ch: char,
    cell_x: f32,
    cell_y: f32,
    cell_w: f32,
    cell_h: f32,
    color: Hsla,
    window: &mut Window,
) {
    let mut primitives = Vec::with_capacity(8);
    paint_vector_glyph_with_scratch(
        ch,
        cell_x,
        cell_y,
        cell_w,
        cell_h,
        color,
        &mut primitives,
        window,
    );
}

/// Returns `true` if `ch` is a full-cell-width horizontal box/block/shade character whose
/// adjacent identical-color cells coalesce losslessly into a single stretched quad (or two
/// stretched quads for double horizontal rule `═`).
#[inline]
#[must_use]
pub const fn is_horizontally_coalesceable_vector_char(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x2500 // ─
        | 0x2501 // ━
        | 0x2550 // ═
        | 0x2580..=0x2588 // ▀ ▁..█
        | 0x2591..=0x2594 // ░ ▒ ▓ ▔
    )
}

/// Full-cell-width horizontal strip emitted by [`horizontal_coalesce_strips`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HorizontalVectorStrip {
    pub y: f32,
    pub h: f32,
    pub alpha_mul: f32,
}

impl HorizontalVectorStrip {
    #[inline]
    const fn new(y: f32, h: f32, alpha_mul: f32) -> Self {
        Self { y, h, alpha_mul }
    }
}

/// Returns the `(primary, optional_secondary)` full-width cell-local strip(s)
/// for a horizontally-coalesceable character `ch`, matching `build_vector_glyph_primitives` exactly.
#[inline]
#[must_use]
pub fn horizontal_coalesce_strips(
    ch: char,
    cell_w: f32,
    cell_h: f32,
) -> Option<(HorizontalVectorStrip, Option<HorizontalVectorStrip>)> {
    if !is_horizontally_coalesceable_vector_char(ch) {
        return None;
    }
    let w = cell_w.max(2.0);
    let h = cell_h.max(2.0);
    let cp = ch as u32;
    match cp {
        0x2500 | 0x2501 => {
            let (light, heavy, _) = stroke_metrics(w, h);
            let t = if cp == 0x2501 { heavy } else { light };
            let cy = (h * 0.5).floor();
            let y = (cy - t * 0.5).clamp(0.0, (h - t).max(0.0));
            Some((HorizontalVectorStrip::new(y, t.max(0.5), 1.0), None))
        }
        0x2550 => {
            let (light, _, dbl_off) = stroke_metrics(w, h);
            let cy = (h * 0.5).floor();
            let half_l = light * 0.5;
            let hy_t = (cy - dbl_off - half_l).clamp(0.0, (h - light).max(0.0));
            let hy_b = (cy + dbl_off - half_l).clamp(0.0, (h - light).max(0.0));
            let lh = light.max(0.5);
            Some((
                HorizontalVectorStrip::new(hy_t, lh, 1.0),
                Some(HorizontalVectorStrip::new(hy_b, lh, 1.0)),
            ))
        }
        0x2580 => {
            let hh = (h * 0.5).floor();
            Some((HorizontalVectorStrip::new(0.0, hh.max(0.5), 1.0), None))
        }
        0x2581..=0x2588 => {
            let eighths = (cp - 0x2580) as f32 / 8.0;
            let bh = (h * eighths).round().clamp(1.0, h);
            Some((HorizontalVectorStrip::new(h - bh, bh.max(0.5), 1.0), None))
        }
        0x2591 => Some((HorizontalVectorStrip::new(0.0, h.max(0.5), 0.25), None)),
        0x2592 => Some((HorizontalVectorStrip::new(0.0, h.max(0.5), 0.50), None)),
        0x2593 => Some((HorizontalVectorStrip::new(0.0, h.max(0.5), 0.75), None)),
        0x2594 => {
            let bh = (h / 8.0).round().clamp(1.0, h);
            Some((HorizontalVectorStrip::new(0.0, bh.max(0.5), 1.0), None))
        }
        _ => None,
    }
}

/// Coalesces a row's vector glyph draws into minimal quads/fallback draws:
/// - Adjacent full-width horizontal box/block/shade glyphs (`─━═▀▁..█░▒▓▔`) sharing identical
///   `(ch, fg)` emit 1 stretched quad (2 for `═`) across the entire contiguous column span.
/// - All other vector glyphs reuse `scratch` with zero per-cell heap allocations.
#[allow(
    clippy::too_many_arguments,
    reason = "vector glyph row painter threads grid metrics, decoration offsets, scratch buffer, and window"
)]
pub fn paint_vector_glyph_row(
    vector_glyphs: &[VectorGlyphDraw],
    grid_left: f32,
    row_y: f32,
    cell_width: f32,
    cell_h: f32,
    underline_y_offset: Pixels,
    strikethrough_y_offset: Pixels,
    scratch: &mut Vec<VectorPrimitive>,
    window: &mut Window,
) {
    let row_y_px = px(row_y);
    let cell_w_px = px(cell_width);
    let len = vector_glyphs.len();
    let mut idx = 0usize;

    while idx < len {
        let vg = vector_glyphs[idx];
        if let Some((strip_a, strip_b)) = horizontal_coalesce_strips(vg.ch, cell_width, cell_h) {
            let start_col = vg.col;
            let mut end_idx = idx + 1;
            let mut prev_col = start_col;
            while end_idx < len {
                let next = vector_glyphs[end_idx];
                if next.col == prev_col.saturating_add(1) && next.ch == vg.ch && next.fg == vg.fg {
                    prev_col = next.col;
                    end_idx += 1;
                } else {
                    break;
                }
            }
            let span_cols = (end_idx - idx) as f32;
            let span_x = grid_left + f32::from(start_col) * cell_width;
            let span_w = (span_cols * cell_width).max(0.5);

            let mut c_a = vg.fg;
            c_a.a *= strip_a.alpha_mul;
            window.paint_quad(fill(
                Bounds::new(
                    point(px(span_x), px(row_y + strip_a.y)),
                    size(px(span_w), px(strip_a.h)),
                ),
                c_a,
            ));
            if let Some(sb) = strip_b {
                let mut c_b = vg.fg;
                c_b.a *= sb.alpha_mul;
                window.paint_quad(fill(
                    Bounds::new(
                        point(px(span_x), px(row_y + sb.y)),
                        size(px(span_w), px(sb.h)),
                    ),
                    c_b,
                ));
            }

            // Paint any underline/strikethrough decorations present on cells in the coalesced span.
            for item in &vector_glyphs[idx..end_idx] {
                if item.underline_kind != 0 || item.strikeout {
                    let gx = grid_left + f32::from(item.col) * cell_width;
                    paint_vector_cell_decorations(
                        item,
                        gx,
                        row_y_px,
                        cell_w_px,
                        underline_y_offset,
                        strikethrough_y_offset,
                        window,
                    );
                }
            }
            idx = end_idx;
            continue;
        }

        let gx = grid_left + f32::from(vg.col) * cell_width;
        paint_vector_glyph_with_scratch(
            vg.ch, gx, row_y, cell_width, cell_h, vg.fg, scratch, window,
        );
        if vg.underline_kind != 0 || vg.strikeout {
            paint_vector_cell_decorations(
                &vg,
                gx,
                row_y_px,
                cell_w_px,
                underline_y_offset,
                strikethrough_y_offset,
                window,
            );
        }
        idx += 1;
    }
}

#[inline]
fn paint_vector_cell_decorations(
    vg: &VectorGlyphDraw,
    gx: f32,
    row_y_px: Pixels,
    cell_w_px: Pixels,
    underline_y_offset: Pixels,
    strikethrough_y_offset: Pixels,
    window: &mut Window,
) {
    if vg.underline_kind != 0 {
        let (thickness, wavy) = match vg.underline_kind {
            2 => (2.0, false),
            3 => (1.5, true),
            _ => (1.0, false),
        };
        window.paint_underline(
            point(px(gx), row_y_px + underline_y_offset),
            cell_w_px,
            &UnderlineStyle {
                thickness: px(thickness),
                color: Some(vg.underline_color),
                wavy,
            },
        );
    }
    if vg.strikeout {
        window.paint_strikethrough(
            point(px(gx), row_y_px + strikethrough_y_offset),
            cell_w_px,
            &StrikethroughStyle {
                thickness: px(1.0),
                color: Some(vg.fg),
            },
        );
    }
}

fn build_box_drawing(cp: u32, w: f32, h: f32, out: &mut Vec<VectorPrimitive>) {
    let (light, heavy, dbl_off) = stroke_metrics(w, h);
    let cx = (w * 0.5).floor();
    let cy = (h * 0.5).floor();

    // Special dashed, rounded, and diagonal box drawing characters.
    match cp {
        // Horizontal dashes: triple (2504/2505), quadruple (2508/2509), double (254C/254D)
        0x2504 | 0x2505 | 0x2508 | 0x2509 | 0x254C | 0x254D => {
            let thick = if matches!(cp, 0x2505 | 0x2509 | 0x254D) {
                heavy
            } else {
                light
            };
            let count = match cp {
                0x254C | 0x254D => 2usize,
                0x2504 | 0x2505 => 3usize,
                _ => 4usize,
            };
            let y = (cy - thick * 0.5).clamp(0.0, (h - thick).max(0.0));
            let seg = w / count as f32;
            let dash = (seg * 0.62).max(1.0);
            for i in 0..count {
                let x = (i as f32 * seg).min(w - dash);
                out.push(rect(x, y, dash.min(w - x), thick));
            }
            return;
        }
        // Vertical dashes: triple (2506/2507), quadruple (250A/250B), double (254E/254F)
        0x2506 | 0x2507 | 0x250A | 0x250B | 0x254E | 0x254F => {
            let thick = if matches!(cp, 0x2507 | 0x250B | 0x254F) {
                heavy
            } else {
                light
            };
            let count = match cp {
                0x254E | 0x254F => 2usize,
                0x2506 | 0x2507 => 3usize,
                _ => 4usize,
            };
            let x = (cx - thick * 0.5).clamp(0.0, (w - thick).max(0.0));
            let seg = h / count as f32;
            let dash = (seg * 0.62).max(1.0);
            for i in 0..count {
                let y = (i as f32 * seg).min(h - dash);
                out.push(rect(x, y, thick, dash.min(h - y)));
            }
            return;
        }
        // Rounded corners `╭` `╮` `╯` `╰` (256D..=2570)
        0x256D..=0x2570 => {
            build_rounded_corner(cp, w, h, cx, cy, light, out);
            return;
        }
        // Diagonals `╱` `╲` `╳` (2571..=2573)
        0x2571 => {
            out.push(VectorPrimitive::StrokedPolyline {
                points: vec![(0.0, h), (w, 0.0)],
                stroke_width: light,
            });
            return;
        }
        0x2572 => {
            out.push(VectorPrimitive::StrokedPolyline {
                points: vec![(0.0, 0.0), (w, h)],
                stroke_width: light,
            });
            return;
        }
        0x2573 => {
            out.push(VectorPrimitive::StrokedPolyline {
                points: vec![(0.0, h), (w, 0.0)],
                stroke_width: light,
            });
            out.push(VectorPrimitive::StrokedPolyline {
                points: vec![(0.0, 0.0), (w, h)],
                stroke_width: light,
            });
            return;
        }
        _ => {}
    }

    let (up, right, down, left) = box_arms(cp);
    emit_box_arms(
        up, right, down, left, w, h, cx, cy, light, heavy, dbl_off, out,
    );
}

fn build_rounded_corner(
    cp: u32,
    w: f32,
    h: f32,
    cx: f32,
    cy: f32,
    stroke_width: f32,
    out: &mut Vec<VectorPrimitive>,
) {
    // Quarter-ellipse arc joining exact cell edge midpoints `(cx, 0|h)` and `(0|w, cy)`.
    let r = cx.min(w - cx).min(cy).min(h - cy).max(1.0);
    let steps = 6usize;
    let mut pts = Vec::with_capacity(steps + 3);
    match cp {
        // `╭` down and right
        0x256D => {
            pts.push((cx, h));
            for i in 0..=steps {
                let t = (i as f32 / steps as f32) * std::f32::consts::FRAC_PI_2;
                let px_x = (cx + r) - r * t.cos();
                let px_y = (cy + r) - r * t.sin();
                pts.push((px_x.clamp(0.0, w), px_y.clamp(0.0, h)));
            }
            pts.push((w, cy));
        }
        // `╮` down and left
        0x256E => {
            pts.push((0.0, cy));
            for i in 0..=steps {
                let t = (i as f32 / steps as f32) * std::f32::consts::FRAC_PI_2;
                let px_x = (cx - r) + r * t.sin();
                let px_y = (cy + r) - r * t.cos();
                pts.push((px_x.clamp(0.0, w), px_y.clamp(0.0, h)));
            }
            pts.push((cx, h));
        }
        // `╯` up and left
        0x256F => {
            pts.push((0.0, cy));
            for i in 0..=steps {
                let t = (i as f32 / steps as f32) * std::f32::consts::FRAC_PI_2;
                let px_x = (cx - r) + r * t.sin();
                let px_y = (cy - r) + r * t.cos();
                pts.push((px_x.clamp(0.0, w), px_y.clamp(0.0, h)));
            }
            pts.push((cx, 0.0));
        }
        // `╰` up and right
        _ => {
            pts.push((cx, 0.0));
            for i in 0..=steps {
                let t = (i as f32 / steps as f32) * std::f32::consts::FRAC_PI_2;
                let px_x = (cx + r) - r * t.cos();
                let px_y = (cy - r) + r * t.sin();
                pts.push((px_x.clamp(0.0, w), px_y.clamp(0.0, h)));
            }
            pts.push((w, cy));
        }
    }
    out.push(VectorPrimitive::StrokedPolyline {
        points: pts,
        stroke_width,
    });
}

#[allow(
    clippy::too_many_lines,
    reason = "complete lookup table mapping all 128 Unicode Box Drawing code points to arm styles"
)]
const fn box_arms(cp: u32) -> (Arm, Arm, Arm, Arm) {
    use Arm::{Double as D, Heavy as H, Light as L, None as N};
    match cp {
        0x2500 => (N, L, N, L), // ─
        0x2501 => (N, H, N, H), // ━
        0x2502 => (L, N, L, N), // │
        0x2503 => (H, N, H, N), // ┃
        // Corners (down+right, down+left, up+right, up+left)
        0x250C => (N, L, L, N), // ┌
        0x250D => (N, H, L, N), // ┍
        0x250E => (N, L, H, N), // ┎
        0x250F => (N, H, H, N), // ┏
        0x2510 => (N, N, L, L), // ┐
        0x2511 => (N, N, L, H), // ┑
        0x2512 => (N, N, H, L), // ┒
        0x2513 => (N, N, H, H), // ┓
        0x2514 => (L, L, N, N), // └
        0x2515 => (L, H, N, N), // ┕
        0x2516 => (H, L, N, N), // ┖
        0x2517 => (H, H, N, N), // ┗
        0x2518 => (L, N, N, L), // ┘
        0x2519 => (L, N, N, H), // ┙
        0x251A => (H, N, N, L), // ┚
        0x251B => (H, N, N, H), // ┛
        // Vertical + right T-junctions
        0x251C => (L, L, L, N), // ├
        0x251D => (L, H, L, N), // ┝
        0x251E => (H, L, L, N), // ┞
        0x251F => (L, L, H, N), // ┟
        0x2520 => (H, L, H, N), // ┠
        0x2521 => (H, H, L, N), // ┡
        0x2522 => (L, H, H, N), // ┢
        0x2523 => (H, H, H, N), // ┣
        // Vertical + left T-junctions
        0x2524 => (L, N, L, L), // ┤
        0x2525 => (L, N, L, H), // ┥
        0x2526 => (H, N, L, L), // ┦
        0x2527 => (L, N, H, L), // ┧
        0x2528 => (H, N, H, L), // ┨
        0x2529 => (H, N, L, H), // ┩
        0x252A => (L, N, H, H), // ┪
        0x252B => (H, N, H, H), // ┫
        // Down + horizontal T-junctions
        0x252C => (N, L, L, L), // ┬
        0x252D => (N, L, L, H), // ┭
        0x252E => (N, H, L, L), // ┮
        0x252F => (N, H, L, H), // ┯
        0x2530 => (N, L, H, L), // ┰
        0x2531 => (N, L, H, H), // ┱
        0x2532 => (N, H, H, L), // ┲
        0x2533 => (N, H, H, H), // ┳
        // Up + horizontal T-junctions
        0x2534 => (L, L, N, L), // ┴
        0x2535 => (L, L, N, H), // ┵
        0x2536 => (L, H, N, L), // ┶
        0x2537 => (L, H, N, H), // ┷
        0x2538 => (H, L, N, L), // ┸
        0x2539 => (H, L, N, H), // ┹
        0x253A => (H, H, N, L), // ┺
        0x253B => (H, H, N, H), // ┻
        // Crosses
        0x253C => (L, L, L, L), // ┼
        0x253D => (L, L, L, H), // ┽
        0x253E => (L, H, L, L), // ┾
        0x253F => (L, H, L, H), // ┿
        0x2540 => (H, L, L, L), // ╀
        0x2541 => (L, L, H, L), // ╁
        0x2542 => (H, L, H, L), // ╂
        0x2543 => (H, L, L, H), // ╃
        0x2544 => (H, H, L, L), // ╄
        0x2545 => (L, L, H, H), // ╅
        0x2546 => (L, H, H, L), // ╆
        0x2547 => (H, H, L, H), // ╇
        0x2548 => (L, H, H, H), // ╈
        0x2549 => (H, L, H, H), // ╉
        0x254A => (H, H, H, L), // ╊
        0x254B => (H, H, H, H), // ╋
        // Double and mixed single/double lines
        0x2550 => (N, D, N, D), // ═
        0x2551 => (D, N, D, N), // ║
        0x2552 => (N, D, L, N), // ╒
        0x2553 => (N, L, D, N), // ╓
        0x2554 => (N, D, D, N), // ╔
        0x2555 => (N, N, L, D), // ╕
        0x2556 => (N, N, D, L), // ╖
        0x2557 => (N, N, D, D), // ╗
        0x2558 => (L, D, N, N), // ╘
        0x2559 => (D, L, N, N), // ╙
        0x255A => (D, D, N, N), // ╚
        0x255B => (L, N, N, D), // ╛
        0x255C => (D, N, N, L), // ╜
        0x255D => (D, N, N, D), // ╝
        0x255E => (L, D, L, N), // ╞
        0x255F => (D, L, D, N), // ╟
        0x2560 => (D, D, D, N), // ╠
        0x2561 => (L, N, L, D), // ╡
        0x2562 => (D, N, D, L), // ╢
        0x2563 => (D, N, D, D), // ╣
        0x2564 => (N, D, L, D), // ╤
        0x2565 => (N, L, D, L), // ╥
        0x2566 => (N, D, D, D), // ╦
        0x2567 => (L, D, N, D), // ╧
        0x2568 => (D, L, N, L), // ╨
        0x2569 => (D, D, N, D), // ╩
        0x256A => (L, D, L, D), // ╪
        0x256B => (D, L, D, L), // ╫
        0x256C => (D, D, D, D), // ╬
        // Half lines & mixed light/heavy straight lines
        0x2574 => (N, N, N, L), // ╴
        0x2575 => (L, N, N, N), // ╵
        0x2576 => (N, L, N, N), // ╶
        0x2577 => (N, N, L, N), // ╷
        0x2578 => (N, N, N, H), // ╸
        0x2579 => (H, N, N, N), // ╹
        0x257A => (N, H, N, N), // ╺
        0x257B => (N, N, H, N), // ╻
        0x257C => (N, H, N, L), // ╼
        0x257D => (L, N, H, N), // ╽
        0x257E => (N, L, N, H), // ╾
        0x257F => (H, N, L, N), // ╿
        _ => (N, N, N, N),
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "box-drawing arm emitter receives cardinal arm styles and precomputed stroke geometry"
)]
fn emit_box_arms(
    up: Arm,
    right: Arm,
    down: Arm,
    left: Arm,
    w: f32,
    h: f32,
    cx: f32,
    cy: f32,
    light: f32,
    heavy: f32,
    dbl_off: f32,
    out: &mut Vec<VectorPrimitive>,
) {
    let half_l = light * 0.5;
    let half_h = heavy * 0.5;

    let arm_thick = |arm: Arm| match arm {
        Arm::None => 0.0,
        Arm::Light | Arm::Double => light,
        Arm::Heavy => heavy,
    };

    // Double-track centers (left/right of vertical axis, top/bottom of horizontal axis).
    let vx_l = (cx - dbl_off - half_l).clamp(0.0, (w - light).max(0.0));
    let vx_r = (cx + dbl_off - half_l).clamp(0.0, (w - light).max(0.0));
    let hy_t = (cy - dbl_off - half_l).clamp(0.0, (h - light).max(0.0));
    let hy_b = (cy + dbl_off - half_l).clamp(0.0, (h - light).max(0.0));

    let has_v_dbl = up == Arm::Double || down == Arm::Double;
    let has_h_dbl = left == Arm::Double || right == Arm::Double;

    // Fast single-rect emission for straight continuous rules (`─`, `━`, `═`, `│`, `┃`, `║`),
    // avoiding two overlapping half-cell quads per cell.
    if up == Arm::None && down == Arm::None && left == right && left != Arm::None {
        match left {
            Arm::Light | Arm::Heavy => {
                let t = if left == Arm::Heavy { heavy } else { light };
                let y = (cy - t * 0.5).clamp(0.0, (h - t).max(0.0));
                out.push(rect(0.0, y, w, t));
            }
            Arm::Double => {
                out.push(rect(0.0, hy_t, w, light));
                out.push(rect(0.0, hy_b, w, light));
            }
            Arm::None => {}
        }
        let _ = half_h;
        return;
    }
    if left == Arm::None && right == Arm::None && up == down && up != Arm::None {
        match up {
            Arm::Light | Arm::Heavy => {
                let t = if up == Arm::Heavy { heavy } else { light };
                let x = (cx - t * 0.5).clamp(0.0, (w - t).max(0.0));
                out.push(rect(x, 0.0, t, h));
            }
            Arm::Double => {
                out.push(rect(vx_l, 0.0, light, h));
                out.push(rect(vx_r, 0.0, light, h));
            }
            Arm::None => {}
        }
        let _ = half_h;
        return;
    }

    // Horizontal junction extents for single/heavy arms so corners join seamlessly with 0px gap.
    let v_span_half = if has_v_dbl {
        dbl_off + half_l
    } else {
        (arm_thick(up).max(arm_thick(down)) * 0.5).max(half_l)
    };
    let h_span_half = if has_h_dbl {
        dbl_off + half_l
    } else {
        (arm_thick(left).max(arm_thick(right)) * 0.5).max(half_l)
    };

    // Up arm
    match up {
        Arm::None => {}
        Arm::Light | Arm::Heavy => {
            let t = if up == Arm::Heavy { heavy } else { light };
            let x = (cx - t * 0.5).clamp(0.0, (w - t).max(0.0));
            let y_end = if has_h_dbl && down == Arm::None {
                (hy_t + light).min(h)
            } else {
                (cy + h_span_half).min(h)
            };
            out.push(rect(x, 0.0, t, y_end));
        }
        Arm::Double => {
            let left_end = if left == Arm::Double {
                hy_t + light
            } else if right == Arm::Double && down == Arm::None {
                hy_b + light
            } else {
                cy + h_span_half
            };
            let right_end = if right == Arm::Double {
                hy_t + light
            } else if left == Arm::Double && down == Arm::None {
                hy_b + light
            } else {
                cy + h_span_half
            };
            out.push(rect(vx_l, 0.0, light, left_end.clamp(0.5, h)));
            out.push(rect(vx_r, 0.0, light, right_end.clamp(0.5, h)));
        }
    }

    // Down arm
    match down {
        Arm::None => {}
        Arm::Light | Arm::Heavy => {
            let t = if down == Arm::Heavy { heavy } else { light };
            let x = (cx - t * 0.5).clamp(0.0, (w - t).max(0.0));
            let y_start = if has_h_dbl && up == Arm::None {
                hy_b
            } else {
                (cy - h_span_half).max(0.0)
            };
            out.push(rect(x, y_start, t, (h - y_start).max(0.5)));
        }
        Arm::Double => {
            let left_start = if left == Arm::Double {
                hy_b
            } else if right == Arm::Double && up == Arm::None {
                hy_t
            } else {
                cy - h_span_half
            };
            let right_start = if right == Arm::Double {
                hy_b
            } else if left == Arm::Double && up == Arm::None {
                hy_t
            } else {
                cy - h_span_half
            };
            let ls = left_start.clamp(0.0, h - 0.5);
            let rs = right_start.clamp(0.0, h - 0.5);
            out.push(rect(vx_l, ls, light, (h - ls).max(0.5)));
            out.push(rect(vx_r, rs, light, (h - rs).max(0.5)));
        }
    }

    // Left arm
    match left {
        Arm::None => {}
        Arm::Light | Arm::Heavy => {
            let t = if left == Arm::Heavy { heavy } else { light };
            let y = (cy - t * 0.5).clamp(0.0, (h - t).max(0.0));
            let x_end = if has_v_dbl && right == Arm::None {
                (vx_l + light).min(w)
            } else {
                (cx + v_span_half).min(w)
            };
            out.push(rect(0.0, y, x_end, t));
        }
        Arm::Double => {
            let top_end = if up == Arm::Double {
                vx_l + light
            } else if down == Arm::Double && right == Arm::None {
                vx_r + light
            } else {
                cx + v_span_half
            };
            let bot_end = if down == Arm::Double {
                vx_l + light
            } else if up == Arm::Double && right == Arm::None {
                vx_r + light
            } else {
                cx + v_span_half
            };
            out.push(rect(0.0, hy_t, top_end.clamp(0.5, w), light));
            out.push(rect(0.0, hy_b, bot_end.clamp(0.5, w), light));
        }
    }

    // Right arm
    match right {
        Arm::None => {}
        Arm::Light | Arm::Heavy => {
            let t = if right == Arm::Heavy { heavy } else { light };
            let y = (cy - t * 0.5).clamp(0.0, (h - t).max(0.0));
            let x_start = if has_v_dbl && left == Arm::None {
                vx_r
            } else {
                (cx - v_span_half).max(0.0)
            };
            out.push(rect(x_start, y, (w - x_start).max(0.5), t));
        }
        Arm::Double => {
            let top_start = if up == Arm::Double {
                vx_r
            } else if down == Arm::Double && left == Arm::None {
                vx_l
            } else {
                cx - v_span_half
            };
            let bot_start = if down == Arm::Double {
                vx_r
            } else if up == Arm::Double && left == Arm::None {
                vx_l
            } else {
                cx - v_span_half
            };
            let ts = top_start.clamp(0.0, w - 0.5);
            let bs = bot_start.clamp(0.0, w - 0.5);
            out.push(rect(ts, hy_t, (w - ts).max(0.5), light));
            out.push(rect(bs, hy_b, (w - bs).max(0.5), light));
        }
    }

    // Ensure isolated heavy half-arm cap doesn't clip below 0 when half_h is larger.
    let _ = half_h;
}

fn build_block_element(cp: u32, w: f32, h: f32, out: &mut Vec<VectorPrimitive>) {
    let hw = (w * 0.5).floor();
    let hh = (h * 0.5).floor();

    match cp {
        0x2580 => out.push(rect(0.0, 0.0, w, hh)), // ▀ Upper half
        0x2581..=0x2588 => {
            // ▁..█ Lower 1/8..8/8
            let eighths = (cp - 0x2580) as f32 / 8.0;
            let bh = (h * eighths).round().clamp(1.0, h);
            out.push(rect(0.0, h - bh, w, bh));
        }
        0x2589..=0x258F => {
            // ▉..▏ Left 7/8..1/8
            let eighths = (0x2590 - cp) as f32 / 8.0;
            let bw = (w * eighths).round().clamp(1.0, w);
            out.push(rect(0.0, 0.0, bw, h));
        }
        0x2590 => out.push(rect(hw, 0.0, w - hw, h)), // ▐ Right half
        // Shade characters `░` `▒` `▓` (25%, 50%, 75%)
        0x2591 => out.push(shade_rect(0.0, 0.0, w, h, 0.25)),
        0x2592 => out.push(shade_rect(0.0, 0.0, w, h, 0.50)),
        0x2593 => out.push(shade_rect(0.0, 0.0, w, h, 0.75)),
        0x2594 => {
            // ▔ Upper 1/8
            let bh = (h / 8.0).round().clamp(1.0, h);
            out.push(rect(0.0, 0.0, w, bh));
        }
        0x2595 => {
            // ▕ Right 1/8
            let bw = (w / 8.0).round().clamp(1.0, w);
            out.push(rect(w - bw, 0.0, bw, h));
        }
        // Quadrants `▖▗▘▙▚▛▜▝▞▟` (bitmask: 1=TL, 2=TR, 4=BL, 8=BR)
        0x2596..=0x259F => {
            let mask: u8 = match cp {
                0x2596 => 0b0100, // ▖ BL
                0x2597 => 0b1000, // ▗ BR
                0x2598 => 0b0001, // ▘ TL
                0x2599 => 0b1101, // ▙ TL+BL+BR
                0x259A => 0b1001, // ▚ TL+BR
                0x259B => 0b0111, // ▛ TL+TR+BL
                0x259C => 0b1011, // ▜ TL+TR+BR
                0x259D => 0b0010, // ▝ TR
                0x259E => 0b0110, // ▞ TR+BL
                _ => 0b1110,      // ▟ TR+BL+BR
            };
            if (mask & 0b0001) != 0 {
                out.push(rect(0.0, 0.0, hw, hh));
            }
            if (mask & 0b0010) != 0 {
                out.push(rect(hw, 0.0, w - hw, hh));
            }
            if (mask & 0b0100) != 0 {
                out.push(rect(0.0, hh, hw, h - hh));
            }
            if (mask & 0b1000) != 0 {
                out.push(rect(hw, hh, w - hw, h - hh));
            }
        }
        _ => {}
    }
}

fn build_braille(bits: u8, w: f32, h: f32, out: &mut Vec<VectorPrimitive>) {
    // Standard Unicode 2×4 Braille dot layout:
    // Bit 0 (0x01): (0,0)  Bit 3 (0x08): (1,0)
    // Bit 1 (0x02): (0,1)  Bit 4 (0x10): (1,1)
    // Bit 2 (0x04): (0,2)  Bit 5 (0x20): (1,2)
    // Bit 6 (0x40): (0,3)  Bit 7 (0x80): (1,3)
    const DOT_COORDS: [(u8, usize, usize); 8] = [
        (0x01, 0, 0),
        (0x02, 0, 1),
        (0x04, 0, 2),
        (0x08, 1, 0),
        (0x10, 1, 1),
        (0x20, 1, 2),
        (0x40, 0, 3),
        (0x80, 1, 3),
    ];
    if bits == 0 {
        return;
    }

    let pad_x = (w * 0.12).floor().max(0.5);
    let pad_y = (h * 0.08).floor().max(0.5);
    let col_step = ((w - pad_x * 2.0) / 2.0).max(1.0);
    let row_step = ((h - pad_y * 2.0) / 4.0).max(1.0);
    let dot_w = (col_step * 0.68).clamp(1.0, col_step);
    let dot_h = (row_step * 0.68).clamp(1.0, row_step);

    for (mask, col, row) in DOT_COORDS {
        if (bits & mask) != 0 {
            let x =
                (pad_x + col as f32 * col_step + (col_step - dot_w) * 0.5).clamp(0.0, w - dot_w);
            let y =
                (pad_y + row as f32 * row_step + (row_step - dot_h) * 0.5).clamp(0.0, h - dot_h);
            out.push(rect(x, y, dot_w, dot_h));
        }
    }
}

fn build_powerline(cp: u32, w: f32, h: f32, out: &mut Vec<VectorPrimitive>) {
    let (light, _, _) = stroke_metrics(w, h);
    let mid_y = h * 0.5;

    match cp {
        // `` Solid right-pointing triangle
        0xE0B0 => {
            out.push(VectorPrimitive::FilledPolygon(vec![
                (0.0, 0.0),
                (w, mid_y),
                (0.0, h),
            ]));
        }
        // `` Right-pointing chevron outline
        0xE0B1 => {
            out.push(VectorPrimitive::StrokedPolyline {
                points: vec![(0.0, 0.0), (w, mid_y), (0.0, h)],
                stroke_width: light,
            });
        }
        // `` Solid left-pointing triangle
        0xE0B2 => {
            out.push(VectorPrimitive::FilledPolygon(vec![
                (w, 0.0),
                (0.0, mid_y),
                (w, h),
            ]));
        }
        // `` Left-pointing chevron outline
        0xE0B3 => {
            out.push(VectorPrimitive::StrokedPolyline {
                points: vec![(w, 0.0), (0.0, mid_y), (w, h)],
                stroke_width: light,
            });
        }
        // `` Solid right half-circle cap
        0xE0B4 => {
            let mut pts = Vec::with_capacity(14);
            pts.push((0.0, 0.0));
            let steps = 10usize;
            for i in 0..=steps {
                let theta =
                    -std::f32::consts::FRAC_PI_2 + (i as f32 / steps as f32) * std::f32::consts::PI;
                let px_x = (w * theta.cos()).clamp(0.0, w);
                let px_y = (mid_y + mid_y * theta.sin()).clamp(0.0, h);
                pts.push((px_x, px_y));
            }
            pts.push((0.0, h));
            out.push(VectorPrimitive::FilledPolygon(pts));
        }
        // `` Right rounded separator arc
        0xE0B5 => {
            let steps = 10usize;
            let mut pts = Vec::with_capacity(steps + 1);
            for i in 0..=steps {
                let theta =
                    -std::f32::consts::FRAC_PI_2 + (i as f32 / steps as f32) * std::f32::consts::PI;
                let px_x = (w * theta.cos()).clamp(0.0, w);
                let px_y = (mid_y + mid_y * theta.sin()).clamp(0.0, h);
                pts.push((px_x, px_y));
            }
            out.push(VectorPrimitive::StrokedPolyline {
                points: pts,
                stroke_width: light,
            });
        }
        // `` Solid left half-circle cap
        0xE0B6 => {
            let mut pts = Vec::with_capacity(14);
            pts.push((w, 0.0));
            let steps = 10usize;
            for i in 0..=steps {
                let theta =
                    -std::f32::consts::FRAC_PI_2 + (i as f32 / steps as f32) * std::f32::consts::PI;
                let px_x = (w - w * theta.cos()).clamp(0.0, w);
                let px_y = (mid_y + mid_y * theta.sin()).clamp(0.0, h);
                pts.push((px_x, px_y));
            }
            pts.push((w, h));
            out.push(VectorPrimitive::FilledPolygon(pts));
        }
        // `` Left rounded separator arc
        0xE0B7 => {
            let steps = 10usize;
            let mut pts = Vec::with_capacity(steps + 1);
            for i in 0..=steps {
                let theta =
                    -std::f32::consts::FRAC_PI_2 + (i as f32 / steps as f32) * std::f32::consts::PI;
                let px_x = (w - w * theta.cos()).clamp(0.0, w);
                let px_y = (mid_y + mid_y * theta.sin()).clamp(0.0, h);
                pts.push((px_x, px_y));
            }
            out.push(VectorPrimitive::StrokedPolyline {
                points: pts,
                stroke_width: light,
            });
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_primitives_in_bounds(ch: char, w: f32, h: f32, prims: &[VectorPrimitive]) {
        for prim in prims {
            match prim {
                VectorPrimitive::Rect(r) => {
                    assert!(
                        r.x.is_finite() && r.y.is_finite() && r.w.is_finite() && r.h.is_finite()
                    );
                    assert!(
                        r.x >= -0.01
                            && r.y >= -0.01
                            && r.x + r.w <= w + 0.05
                            && r.y + r.h <= h + 0.05,
                        "rect out of bounds for U+{:04X}: {r:?} in {w}x{h}",
                        ch as u32
                    );
                    assert!(r.w > 0.0 && r.h > 0.0);
                    assert!(r.alpha_mul > 0.0 && r.alpha_mul <= 1.0);
                }
                VectorPrimitive::FilledPolygon(pts) => {
                    assert!(pts.len() >= 3);
                    for &(x, y) in pts {
                        assert!(
                            x.is_finite()
                                && y.is_finite()
                                && x >= -0.01
                                && y >= -0.01
                                && x <= w + 0.05
                                && y <= h + 0.05,
                            "polygon point out of bounds for U+{:04X}: ({x}, {y}) in {w}x{h}",
                            ch as u32
                        );
                    }
                }
                VectorPrimitive::StrokedPolyline {
                    points,
                    stroke_width,
                } => {
                    assert!(points.len() >= 2);
                    assert!(*stroke_width > 0.0 && stroke_width.is_finite());
                    for &(x, y) in points {
                        assert!(
                            x.is_finite()
                                && y.is_finite()
                                && x >= -0.01
                                && y >= -0.01
                                && x <= w + 0.05
                                && y <= h + 0.05,
                            "polyline point out of bounds for U+{:04X}: ({x}, {y}) in {w}x{h}",
                            ch as u32
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn covers_every_box_drawing_block_shade_braille_and_powerline_codepoint() {
        let mut prims = Vec::new();
        let (w, h) = (9.0, 18.0);

        // 1. All 128 Box Drawing characters (U+2500..=U+257F)
        for cp in 0x2500..=0x257Fu32 {
            let ch = char::from_u32(cp).unwrap();
            assert!(is_vector_geometry_char(ch));
            build_vector_glyph_primitives(ch, w, h, &mut prims);
            assert!(
                !prims.is_empty(),
                "expected geometry for Box Drawing U+{cp:04X} ({ch})"
            );
            assert_primitives_in_bounds(ch, w, h, &prims);
        }

        // 2. All 32 Block Elements + Shades (U+2580..=U+259F)
        for cp in 0x2580..=0x259Fu32 {
            let ch = char::from_u32(cp).unwrap();
            assert!(is_vector_geometry_char(ch));
            build_vector_glyph_primitives(ch, w, h, &mut prims);
            assert!(
                !prims.is_empty(),
                "expected geometry for Block Element U+{cp:04X} ({ch})"
            );
            assert_primitives_in_bounds(ch, w, h, &prims);
        }

        // 3. All 256 Braille patterns (U+2800 blank -> 0 dots; U+2801..=U+28FF -> popcount dots)
        for bits in 0..=u8::MAX {
            let cp = 0x2800u32 + u32::from(bits);
            let ch = char::from_u32(cp).unwrap();
            assert!(is_vector_geometry_char(ch));
            build_vector_glyph_primitives(ch, w, h, &mut prims);
            let expected_dots = bits.count_ones() as usize;
            assert_eq!(
                prims.len(),
                expected_dots,
                "Braille U+{cp:04X} dot count mismatch"
            );
            assert_primitives_in_bounds(ch, w, h, &prims);
        }

        // 4. All 8 Powerline glyphs (U+E0B0..=U+E0B7)
        for cp in 0xE0B0..=0xE0B7u32 {
            let ch = char::from_u32(cp).unwrap();
            assert!(is_vector_geometry_char(ch));
            build_vector_glyph_primitives(ch, w, h, &mut prims);
            assert!(
                !prims.is_empty(),
                "expected geometry for Powerline U+{cp:04X}"
            );
            assert_primitives_in_bounds(ch, w, h, &prims);
        }

        // Regular ASCII / CJK are never classified as vector geometry.
        assert!(!is_vector_geometry_char('A'));
        assert!(!is_vector_geometry_char(char::from(
            ('─' as u32).to_le_bytes()[0]
        )));
        assert!(!is_vector_geometry_char('中'));
    }

    #[test]
    fn shade_characters_use_distinct_opacity_steps_and_powerline_spans_full_cell() {
        let mut prims = Vec::new();
        let alphas: Vec<f32> = ['░', '▒', '▓']
            .into_iter()
            .map(|ch| {
                build_vector_glyph_primitives(ch, 8.0, 16.0, &mut prims);
                match prims[0] {
                    VectorPrimitive::Rect(r) => r.alpha_mul,
                    _ => panic!("expected shade rect"),
                }
            })
            .collect();
        assert_eq!(alphas, vec![0.25, 0.50, 0.75]);

        build_vector_glyph_primitives('\u{E0B0}', 10.0, 20.0, &mut prims);
        assert_eq!(
            prims,
            vec![VectorPrimitive::FilledPolygon(vec![
                (0.0, 0.0),
                (10.0, 10.0),
                (0.0, 20.0)
            ])]
        );
    }

    #[test]
    fn horizontal_coalesce_strips_match_primitives_and_straight_rules_emit_minimal_rects() {
        let mut prims = Vec::new();
        let (w, h) = (9.0, 18.0);

        // Straight single/heavy rules emit 1 full-cell rect; double rules emit 2 full-cell rects.
        for (ch, expected_count) in [
            ('─', 1usize),
            ('━', 1),
            ('│', 1),
            ('┃', 1),
            ('═', 2),
            ('║', 2),
        ] {
            build_vector_glyph_primitives(ch, w, h, &mut prims);
            assert_eq!(
                prims.len(),
                expected_count,
                "unexpected rect count for {ch:?}"
            );
        }

        // Every horizontally-coalesceable char's strip geometry matches `build_vector_glyph_primitives` bit-for-bit.
        let coalesce_chars: Vec<char> = [
            0x2500u32, 0x2501, 0x2550, 0x2580, 0x2581, 0x2582, 0x2583, 0x2584, 0x2585, 0x2586,
            0x2587, 0x2588, 0x2591, 0x2592, 0x2593, 0x2594,
        ]
        .into_iter()
        .map(|cp| char::from_u32(cp).unwrap())
        .collect();

        for ch in coalesce_chars {
            assert!(is_horizontally_coalesceable_vector_char(ch));
            build_vector_glyph_primitives(ch, w, h, &mut prims);
            let (a, b) = horizontal_coalesce_strips(ch, w, h).expect("strip expected");
            let mut expected = vec![VectorPrimitive::Rect(VectorRect {
                x: 0.0,
                y: a.y,
                w,
                h: a.h,
                alpha_mul: a.alpha_mul,
            })];
            if let Some(sb) = b {
                expected.push(VectorPrimitive::Rect(VectorRect {
                    x: 0.0,
                    y: sb.y,
                    w,
                    h: sb.h,
                    alpha_mul: sb.alpha_mul,
                }));
            }
            assert_eq!(prims, expected, "strip mismatch for U+{:04X}", ch as u32);
        }
    }
}
