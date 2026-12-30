#!/usr/bin/env python3
"""
Lossless 2x Retina PNG stitcher, overlap seam verifier, chapter slicer,
and composite preview generator for Pawsh marketing posters.
"""

import argparse
import json
import os
import sys
from PIL import Image, ImageChops, ImageDraw, ImageFont

# Allow very tall Retina posters (e.g. 2400 x 25000 = 60M pixels)
Image.MAX_IMAGE_PIXELS = 250_000_000


def stitch_tiles(manifest_path: str) -> dict:
    with open(manifest_path, "r", encoding="utf-8") as f:
        m = json.load(f)

    dpr = int(m["dpr"])
    css_width = int(m["cssWidth"])
    css_height = int(m["cssHeight"])
    phys_width = css_width * dpr
    phys_height = css_height * dpr

    canvas = Image.new("RGBA", (phys_width, phys_height), (0, 0, 0, 255))
    tiles = m["tiles"]

    seam_checks = []
    prev_end_phys = 0
    prev_strip = None

    for idx, tile in enumerate(tiles):
        tile_img = Image.open(tile["path"]).convert("RGBA")
        # Tile covers [actualScrollY, actualScrollY + viewportHeight) in CSS px
        scroll_y_css = float(tile["actualScrollY"])
        copy_from_css = float(tile["copyFromCss"])
        copy_to_css = float(tile["copyToCss"])

        src_top = round((copy_from_css - scroll_y_css) * dpr)
        src_bottom = round((copy_to_css - scroll_y_css) * dpr)
        dst_top = round(copy_from_css * dpr)

        # Clamp within tile bounds safely
        src_top = max(0, min(src_top, tile_img.height))
        src_bottom = max(src_top, min(src_bottom, tile_img.height))

        # Overlap verification against already-pasted pixels above dst_top
        if idx > 0 and src_top > 0 and dst_top > 0:
            overlap_h = min(src_top, dst_top, 120 * dpr)
            if overlap_h > 0:
                new_ov = tile_img.crop((0, src_top - overlap_h, phys_width, src_top))
                existing_ov = canvas.crop((0, dst_top - overlap_h, phys_width, dst_top))
                diff = ImageChops.difference(new_ov, existing_ov)
                bbox = diff.getbbox()
                if bbox is None:
                    max_diff = 0
                    mean_diff = 0.0
                else:
                    # Compute max channel diff & mean across pixels
                    extrema = diff.getextrema()
                    max_diff = max(e[1] for e in extrema[:3])
                    # Fast mean estimate from histogram
                    hist = diff.convert("RGB").histogram()
                    total_vals = overlap_h * phys_width * 3
                    weighted = sum((i % 256) * count for i, count in enumerate(hist))
                    mean_diff = weighted / total_vals if total_vals else 0.0
                seam_checks.append({
                    "tileIndex": idx,
                    "seamYPhys": dst_top,
                    "overlapHeightPhys": overlap_h,
                    "maxChannelDiff": max_diff,
                    "meanChannelDiff": round(mean_diff, 5),
                })

        crop = tile_img.crop((0, src_top, min(tile_img.width, phys_width), src_bottom))
        canvas.paste(crop, (0, dst_top))
        prev_end_phys = dst_top + crop.height

    # Convert to RGB (posters are opaque; saves ~25% PNG size and avoids viewer alpha quirks)
    final_img = canvas.convert("RGB")
    out_png = m["outputPng"]
    os.makedirs(os.path.dirname(out_png), exist_ok=True)
    final_img.save(out_png, format="PNG", optimize=True, compress_level=6)
    file_size = os.path.getsize(out_png)

    # Save per-chapter slices with exact transition-snapped integer boundaries
    slices_info = []
    slices_dir = m.get("slicesDir")
    locale = m.get("locale", "poster")
    chapters = m.get("chapters", [])
    if slices_dir and chapters:
        os.makedirs(slices_dir, exist_ok=True)
        # Compute exact transition cut rows between consecutive chapters so
        # every slice has 0px top/bottom bleed and slices sum exactly to phys_height.
        cuts = [0]
        for ch_idx in range(1, len(chapters)):
            nominal = max(1, min(phys_height - 1, round(chapters[ch_idx]["top"] * dpr)))
            # Inspect the left outer margin pixel across [nominal - 8, nominal + 8]
            # to locate the exact physical row where dark (#000000) <-> light (#F5F5F7) switches.
            lo = max(1, nominal - 8)
            hi = min(phys_height - 1, nominal + 8)
            prev_is_light = final_img.getpixel((4, lo - 1))[0] > 128
            snapped = nominal
            for y in range(lo, hi + 1):
                cur_is_light = final_img.getpixel((4, y))[0] > 128
                if cur_is_light != prev_is_light:
                    snapped = y
                    break
            cuts.append(snapped)
        cuts.append(phys_height)

        for ch_idx, ch in enumerate(chapters, start=1):
            top_p = cuts[ch_idx - 1]
            bot_p = cuts[ch_idx]
            slice_img = final_img.crop((0, top_p, phys_width, bot_p))
            slice_name = f"{locale}-{ch_idx:02d}.png"
            slice_path = os.path.join(slices_dir, slice_name)
            slice_img.save(slice_path, format="PNG", optimize=True, compress_level=6)
            slices_info.append({
                "index": ch_idx,
                "id": ch.get("id", f"chapter-{ch_idx:02d}"),
                "path": slice_path,
                "width": slice_img.width,
                "height": slice_img.height,
                "topPhys": top_p,
                "bottomPhys": bot_p,
                "topEdgeRGB": list(slice_img.getpixel((4, 0))),
                "bottomEdgeRGB": list(slice_img.getpixel((4, slice_img.height - 1))),
                "bytes": os.path.getsize(slice_path),
            })

    return {
        "outputPng": out_png,
        "width": final_img.width,
        "height": final_img.height,
        "bytes": file_size,
        "pastedHeight": prev_end_phys,
        "seamChecks": seam_checks,
        "maxSeamDiff": max((s["maxChannelDiff"] for s in seam_checks), default=0),
        "slices": slices_info,
    }


def make_composite(en_slices_dir: str, cn_slices_dir: str, out_path: str, chapters=(1, 5)):
    """Build a crisp side-by-side EN vs CN preview sheet (e.g. Hero + Bento) for board review."""
    pairs = []
    for ch_num in chapters:
        en_p = os.path.join(en_slices_dir, f"en-{ch_num:02d}.png")
        cn_p = os.path.join(cn_slices_dir, f"cn-{ch_num:02d}.png")
        if os.path.exists(en_p) and os.path.exists(cn_p):
            pairs.append((ch_num, Image.open(en_p).convert("RGB"), Image.open(cn_p).convert("RGB")))

    if not pairs:
        raise RuntimeError("No matching EN/CN slices found for composite preview")

    target_col_w = 1080
    pad = 40
    gap = 32
    label_h = 44

    scaled_rows = []
    total_h = pad
    for ch_num, en_im, cn_im in pairs:
        en_h = round(en_im.height * (target_col_w / en_im.width))
        cn_h = round(cn_im.height * (target_col_w / cn_im.width))
        en_r = en_im.resize((target_col_w, en_h), Image.Resampling.LANCZOS)
        cn_r = cn_im.resize((target_col_w, cn_h), Image.Resampling.LANCZOS)
        row_h = max(en_h, cn_h)
        scaled_rows.append((ch_num, en_r, cn_r, row_h))
        total_h += label_h + row_h + pad

    canvas_w = pad * 2 + target_col_w * 2 + gap
    sheet = Image.new("RGB", (canvas_w, total_h), (12, 12, 14))
    draw = ImageDraw.Draw(sheet)

    y = pad
    for ch_num, en_r, cn_r, row_h in scaled_rows:
        draw.text((pad, y + 10), f"EN — Chapter {ch_num:02d}", fill=(200, 200, 208))
        draw.text((pad + target_col_w + gap, y + 10), f"CN — Chapter {ch_num:02d}", fill=(200, 200, 208))
        y += label_h
        sheet.paste(en_r, (pad, y))
        sheet.paste(cn_r, (pad + target_col_w + gap, y))
        y += row_h + pad

    os.makedirs(os.path.dirname(out_path), exist_ok=True)
    sheet.save(out_path, format="PNG", optimize=True, compress_level=6)
    return {"path": out_path, "width": sheet.width, "height": sheet.height, "bytes": os.path.getsize(out_path)}


def main():
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest="cmd", required=True)

    p_stitch = sub.add_parser("stitch")
    p_stitch.add_argument("manifest")

    p_comp = sub.add_parser("composite")
    p_comp.add_argument("--slices-dir", required=True)
    p_comp.add_argument("--out", required=True)
    p_comp.add_argument("--chapters", default="1,5")

    args = parser.parse_args()
    if args.cmd == "stitch":
        res = stitch_tiles(args.manifest)
        print(json.dumps(res, indent=2))
    elif args.cmd == "composite":
        chaps = [int(x.strip()) for x in args.chapters.split(",") if x.strip()]
        res = make_composite(args.slices_dir, args.slices_dir, args.out, chapters=chaps)
        print(json.dumps(res, indent=2))


if __name__ == "__main__":
    main()
