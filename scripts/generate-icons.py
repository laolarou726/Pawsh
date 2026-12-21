#!/usr/bin/env python3
"""Package Pawsh's Nano Banana 3D Light & Dark master icons for macOS, Windows, and Linux.

Inputs under assets/icons/source/:
  - pawsh-light-full.png  (1024x1024 full-bleed Light Mode master artwork)
  - pawsh-dark-full.png   (1024x1024 full-bleed Dark Mode master artwork)

Outputs under assets/icons/:
  - pawsh-light-1024.png, pawsh-dark-1024.png  (macOS-proportioned squircle PNGs)
  - pawsh-glyph.svg                            (24x24 monochrome cat-head terminal brand glyph)
  - macos/AppIcon.icon/                        (Apple Icon Composer adaptive Light + Dark bundle)
  - macos/Assets.car                           (Compiled Xcode Asset Catalog for macOS Light/Dark)
  - macos/AppIcon.icns                         (macOS fallback .icns, Light)
  - macos/AppIcon-dark.icns                    (Standalone macOS Dark .icns)
  - windows/pawsh.ico                          (Full-bleed Windows 11 multi-res 16..256px ICO)
  - windows/pawsh-256.png                      (Full-bleed 256x256 Windows PNG)
  - linux/pawsh.svg                            (Scalable Freedesktop SVG)
  - linux/hicolor/*/apps/pawsh.png             (16, 24, 32, 48, 64, 128, 256, 512px PNGs)
"""

from __future__ import annotations

import argparse
import base64
import json
import math
import os
import shutil
import struct
import subprocess
import tempfile
from io import BytesIO
from pathlib import Path
from PIL import Image, ImageChops, ImageDraw, ImageFilter

REPO_ROOT = Path(__file__).resolve().parent.parent
ICONS_DIR = REPO_ROOT / "assets" / "icons"
SOURCE_DIR = ICONS_DIR / "source"
MACOS_DIR = ICONS_DIR / "macos"
WINDOWS_DIR = ICONS_DIR / "windows"
LINUX_DIR = ICONS_DIR / "linux"

WINDOWS_ICO_SIZES: tuple[int, ...] = (16, 20, 24, 30, 32, 36, 40, 48, 64, 96, 128, 256)
WINDOWS_SQUIRCLE_N: float = 5.2

PAWSH_GLYPH_SVG = (
    '<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" '
    'fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round">'
    '<path d="M2.5 14.5l1.7-5.7c.3-.9 1.4-1.1 2-.4l2.9 3.3c1.4.3 2.7.9 3.8 1.8'
    'l3.8-1.5c.9-.3 1.7.5 1.4 1.4l-1.9 5.3c-.2.8-.6 1.6-1.1 2.3"/>'
    '<circle cx="6.2" cy="15.4" r="1.2" fill="#000000" stroke="none"/>'
    '<circle cx="10.8" cy="17.8" r="1.2" fill="#000000" stroke="none"/>'
    '<polyline points="13.2 4.2 16.4 6.8 13.2 9.4"/>'
    '<line x1="17.4" y1="9.8" x2="21.2" y2="9.8"/>'
    "</svg>"
)


def squircle_polygon(cx: float, cy: float, half: float, n: float = 4.6, steps: int = 480) -> list[tuple[float, float]]:
    pts: list[tuple[float, float]] = []
    for i in range(steps):
        t = 2.0 * math.pi * i / steps
        ct = math.cos(t)
        st = math.sin(t)
        x = cx + half * math.copysign(abs(ct) ** (2.0 / n), ct)
        y = cy + half * math.copysign(abs(st) ** (2.0 / n), st)
        pts.append((x, y))
    return pts


def make_squircle_mask(size: int, half: float, n: float = 4.6, ss: int = 2) -> Image.Image:
    S = size * ss
    mask = Image.new("L", (S, S), 0)
    draw = ImageDraw.Draw(mask)
    pts = squircle_polygon(S / 2.0, S / 2.0, half * ss, n=n)
    draw.polygon(pts, fill=255)
    return mask.resize((size, size), Image.Resampling.LANCZOS)


def make_gradient_rim(
    size: int,
    half: float,
    *,
    n: float = WINDOWS_SQUIRCLE_N,
    width: float = 1.0,
    top_rgba: tuple[int, int, int, int] = (170, 212, 255, 68),
    bot_rgba: tuple[int, int, int, int] = (125, 175, 240, 28),
    ss: int = 8,
) -> Image.Image:
    """Create a subtle top-lit hairline inner specular bevel clipped cleanly to the squircle."""
    outer = make_squircle_mask(size, half, n=n, ss=ss)
    inner = make_squircle_mask(size, max(1.0, half - width), n=n, ss=ss)
    ring_mask = ImageChops.subtract(outer, inner)

    col = Image.new("RGBA", (1, size))
    denom = max(1, size - 1)
    for y in range(size):
        t = y / denom
        col.putpixel(
            (0, y),
            (
                int(round(top_rgba[0] * (1.0 - t) + bot_rgba[0] * t)),
                int(round(top_rgba[1] * (1.0 - t) + bot_rgba[1] * t)),
                int(round(top_rgba[2] * (1.0 - t) + bot_rgba[2] * t)),
                int(round(top_rgba[3] * (1.0 - t) + bot_rgba[3] * t)),
            ),
        )
    grad = col.resize((size, size), Image.Resampling.NEAREST)
    grad.putalpha(ImageChops.multiply(grad.getchannel("A"), ring_mask))
    return grad


def render_windows_icon(source_full: Image.Image, size: int) -> Image.Image:
    """Render a full-bleed Windows 11 squircle icon directly at `size`x`size`.

    Windows taskbar/Explorer already provides outer padding inside each icon slot, so standard
    Windows 11 app icons fill 100% of the canvas (unlike macOS HIG's 824/1024 padded squircle).
    Rendering per target size also lets us apply a crisp, resolution-aware hairline specular rim
    and gentle small-size sharpening so the dark tile separates cleanly on dark & light taskbars.
    """
    half = size / 2.0
    fitted = source_full.resize((size, size), Image.Resampling.LANCZOS)
    if size <= 48:
        fitted = fitted.filter(ImageFilter.UnsharpMask(radius=0.7, percent=25, threshold=4))

    ss = 8 if size <= 64 else 4
    mask = make_squircle_mask(size, half, n=WINDOWS_SQUIRCLE_N, ss=ss)
    out = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    out.paste(fitted, (0, 0), mask)

    rim_width = 0.72 + 0.0045 * size
    rim = make_gradient_rim(size, half, n=WINDOWS_SQUIRCLE_N, width=rim_width, ss=ss)
    out.alpha_composite(rim)
    return out


def make_rim_overlay(size: int, half: float, color_rgba: tuple[int, int, int, int], width: float = 3.0) -> Image.Image:
    ss = 2
    S = size * ss
    rim = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    draw = ImageDraw.Draw(rim)
    pts = squircle_polygon(S / 2.0, S / 2.0, (half - width * 0.5) * ss, n=4.6)
    draw.polygon(pts, outline=color_rgba, width=max(1, int(round(width * ss))))
    return rim.resize((size, size), Image.Resampling.LANCZOS)


def crop_zoom(im: Image.Image, zoom: float) -> Image.Image:
    if abs(zoom - 1.0) < 1e-4:
        return im.copy()
    w, h = im.size
    nw = w / zoom
    nh = h / zoom
    left = (w - nw) / 2.0
    top = (h - nh) / 2.0
    return im.crop((left, top, left + nw, top + nh)).resize((w, h), Image.Resampling.LANCZOS)


def render_squircle_tile(
    source_full: Image.Image,
    *,
    tile_half: float,
    zoom: float = 1.0,
    with_shadow: bool = True,
    rim_rgba: tuple[int, int, int, int] = (255, 255, 255, 70),
    rim_width: float = 3.0,
    shadow_alpha: float = 0.28,
) -> Image.Image:
    """Clip a full-bleed 1024x1024 source image into a crisp Apple-style squircle tile."""
    size = 1024
    # Fit source cleanly inside the tile bounding box with optional zoom
    tile_box = int(round(tile_half * 2.0))
    fitted_src = crop_zoom(source_full, zoom).resize((tile_box, tile_box), Image.Resampling.LANCZOS)

    canvas_src = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    offset = (size - tile_box) // 2
    canvas_src.paste(fitted_src, (offset, offset))

    mask = make_squircle_mask(size, tile_half, n=4.6)
    out = Image.new("RGBA", (size, size), (0, 0, 0, 0))

    if with_shadow:
        sh = Image.new("RGBA", (size, size), (0, 0, 0, 0))
        sh_mask = mask.point(lambda p: int(p * shadow_alpha))
        sh.paste((8, 12, 22, 255), (0, 18), sh_mask)
        sh = sh.filter(ImageFilter.GaussianBlur(22))
        out.alpha_composite(sh)

        sh2 = Image.new("RGBA", (size, size), (0, 0, 0, 0))
        sh2_mask = mask.point(lambda p: int(p * (shadow_alpha * 0.55)))
        sh2.paste((8, 12, 22, 255), (0, 5), sh2_mask)
        sh2 = sh2.filter(ImageFilter.GaussianBlur(6))
        out.alpha_composite(sh2)

    tile = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    tile.paste(canvas_src, (0, 0), mask)
    out.alpha_composite(tile)

    if rim_rgba[3] > 0:
        rim = make_rim_overlay(size, tile_half, rim_rgba, width=rim_width)
        rim_clipped = Image.new("RGBA", (size, size), (0, 0, 0, 0))
        rim_clipped.paste(rim, (0, 0), mask)
        out.alpha_composite(rim_clipped)

    return out


def build_icns(master_1024: Image.Image, out_icns: Path) -> None:
    """Build a standard macOS .icns containing all 1x/2x sizes via iconutil."""
    with tempfile.TemporaryDirectory() as tmp:
        iconset = Path(tmp) / "AppIcon.iconset"
        iconset.mkdir(parents=True)
        specs = [
            ("icon_16x16.png", 16),
            ("icon_16x16@2x.png", 32),
            ("icon_32x32.png", 32),
            ("icon_32x32@2x.png", 64),
            ("icon_128x128.png", 128),
            ("icon_128x128@2x.png", 256),
            ("icon_256x256.png", 256),
            ("icon_256x256@2x.png", 512),
            ("icon_512x512.png", 512),
            ("icon_512x512@2x.png", 1024),
        ]
        for filename, sz in specs:
            resized = master_1024 if sz == 1024 else master_1024.resize((sz, sz), Image.Resampling.LANCZOS)
            resized.save(iconset / filename, "PNG")
        out_icns.parent.mkdir(parents=True, exist_ok=True)
        subprocess.run(["iconutil", "-c", "icns", str(iconset), "-o", str(out_icns)], check=True)


def build_windows_ico(
    source_full: Image.Image,
    out_ico: Path,
    sizes: tuple[int, ...] = WINDOWS_ICO_SIZES,
) -> None:
    """Write a crisp multi-resolution Windows .ico rendered natively at every DPI size."""
    frames: list[tuple[int, bytes]] = []
    for sz in sizes:
        im = render_windows_icon(source_full, sz)
        buf = BytesIO()
        im.save(buf, format="PNG", optimize=True)
        frames.append((sz, buf.getvalue()))

    header = struct.pack("<HHH", 0, 1, len(frames))
    directory = bytearray()
    offset = 6 + 16 * len(frames)
    payload = bytearray()
    for sz, data in frames:
        dim = 0 if sz >= 256 else sz
        directory += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(data), offset)
        payload += data
        offset += len(data)

    out_ico.parent.mkdir(parents=True, exist_ok=True)
    out_ico.write_bytes(header + bytes(directory) + bytes(payload))


def build_macos_icon_bundle_and_car(light_full: Image.Image, dark_full: Image.Image) -> None:
    """Create macos/AppIcon.icon (adaptive Light + Dark) and compile Assets.car via Xcode actool."""
    icon_bundle = MACOS_DIR / "AppIcon.icon"
    if icon_bundle.exists():
        shutil.rmtree(icon_bundle)
    assets_dir = icon_bundle / "Assets"
    assets_dir.mkdir(parents=True)

    # Keep exact 1.0x framing so left-edge peeking cat and right-side '_' stay perfectly framed
    light_full.save(assets_dir / "pawsh-light.png", "PNG", optimize=True)
    dark_full.save(assets_dir / "pawsh-dark.png", "PNG", optimize=True)

    manifest = {
        "fill-specializations": [
            {
                "value": {
                    "linear-gradient": [
                        "srgb:0.98824,0.99216,1.00000,1.00000",
                        "srgb:0.86275,0.90196,0.96471,1.00000",
                    ]
                }
            },
            {
                "appearance": "dark",
                "value": {
                    "linear-gradient": [
                        "srgb:0.10980,0.14118,0.21961,1.00000",
                        "srgb:0.02745,0.03922,0.06667,1.00000",
                    ]
                },
            },
        ],
        "groups": [
            {
                "name": "PawshCatTerminal",
                "layers": [
                    {
                        "name": "pawsh-light",
                        "image-name": "pawsh-light.png",
                        "hidden-specializations": [
                            {"value": False},
                            {"appearance": "dark", "value": True},
                        ],
                    },
                    {
                        "name": "pawsh-dark",
                        "image-name": "pawsh-dark.png",
                        "hidden-specializations": [
                            {"value": True},
                            {"appearance": "dark", "value": False},
                        ],
                    },
                ],
                "specular": True,
            }
        ],
        "supported-platforms": {"squares": ["macOS"]},
    }
    (icon_bundle / "icon.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")

    env = dict(os.environ)
    xcode_dev = Path("/Applications/Xcode.app/Contents/Developer")
    if xcode_dev.exists():
        env["DEVELOPER_DIR"] = str(xcode_dev)

    with tempfile.TemporaryDirectory() as tmp:
        tmp_out = Path(tmp) / "compiled"
        tmp_out.mkdir(parents=True)
        partial_plist = Path(tmp) / "partial-info.plist"
        res = subprocess.run(
            [
                "xcrun",
                "actool",
                str(icon_bundle),
                "--compile",
                str(tmp_out),
                "--output-format",
                "human-readable-text",
                "--app-icon",
                "AppIcon",
                "--include-all-app-icons",
                "--enable-on-demand-resources",
                "NO",
                "--development-region",
                "en",
                "--target-device",
                "mac",
                "--minimum-deployment-target",
                "14.0",
                "--platform",
                "macosx",
                "--output-partial-info-plist",
                str(partial_plist),
            ],
            env=env,
            capture_output=True,
            text=True,
        )
        if res.returncode != 0:
            raise RuntimeError(f"actool failed (rc={res.returncode}):\n{res.stdout}\n{res.stderr}")
        shutil.copy2(tmp_out / "Assets.car", MACOS_DIR / "Assets.car")
        print(f"Compiled {MACOS_DIR / 'Assets.car'} ({(MACOS_DIR / 'Assets.car').stat().st_size:,} bytes)")


def write_embedded_svg(png_512: Image.Image, out_svg: Path) -> None:
    """Wrap a lossless 512px squircle RGBA PNG inside a clean scalable SVG for Linux hicolor."""
    buf = BytesIO()
    png_512.save(buf, format="PNG", optimize=True)
    b64 = base64.b64encode(buf.getvalue()).decode("ascii")
    svg = (
        '<svg xmlns="http://www.w3.org/2000/svg" width="512" height="512" viewBox="0 0 512 512">\n'
        f'  <image width="512" height="512" href="data:image/png;base64,{b64}"/>\n'
        "</svg>\n"
    )
    out_svg.parent.mkdir(parents=True, exist_ok=True)
    out_svg.write_text(svg, encoding="utf-8")


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="Package Pawsh application icons from master artwork.")
    parser.add_argument(
        "--target",
        choices=("all", "macos", "windows", "linux"),
        default="all",
        help="Platform icon set to regenerate (default: all).",
    )
    return parser.parse_args()


def main() -> None:
    args = parse_args()
    target = args.target

    light_path = SOURCE_DIR / "pawsh-light-full.png"
    dark_path = SOURCE_DIR / "pawsh-dark-full.png"
    if not light_path.exists() or not dark_path.exists():
        raise FileNotFoundError(f"Missing master images in {SOURCE_DIR}")

    light_full = Image.open(light_path).convert("RGBA")
    dark_full = Image.open(dark_path).convert("RGBA")

    # 1. Save 24x24 monochrome cat-head terminal brand glyph
    if target == "all":
        (ICONS_DIR / "pawsh-glyph.svg").write_text(PAWSH_GLYPH_SVG + "\n", encoding="utf-8")

    # 2. macOS HIG 824x824 squircle masters (Light & Dark) + .icns + adaptive Assets.car
    if target in ("all", "macos"):
        macos_light = render_squircle_tile(
            light_full,
            tile_half=412.0,
            zoom=1.0,
            with_shadow=True,
            rim_rgba=(185, 200, 224, 145),
            rim_width=3.0,
            shadow_alpha=0.22,
        )
        macos_dark = render_squircle_tile(
            dark_full,
            tile_half=412.0,
            zoom=1.0,
            with_shadow=True,
            rim_rgba=(147, 197, 253, 88),
            rim_width=3.0,
            shadow_alpha=0.40,
        )
        macos_light.save(ICONS_DIR / "pawsh-light-1024.png", "PNG", optimize=True)
        macos_dark.save(ICONS_DIR / "pawsh-dark-1024.png", "PNG", optimize=True)

        has_macos_tools = shutil.which("xcrun") is not None and shutil.which("iconutil") is not None
        if has_macos_tools:
            build_macos_icon_bundle_and_car(light_full, dark_full)
            build_icns(macos_light, MACOS_DIR / "AppIcon.icns")
            build_icns(macos_dark, MACOS_DIR / "AppIcon-dark.icns")
            print(f"Built {MACOS_DIR / 'AppIcon.icns'} & {MACOS_DIR / 'AppIcon-dark.icns'}")
        elif target == "macos":
            raise RuntimeError("macOS icon compilation requires Xcode 'xcrun' and 'iconutil' on PATH")
        else:
            print("Skipping macOS Assets.car & .icns compilation (xcrun/iconutil not available on this OS)")

    # 3. Windows 11 full-bleed multi-DPI .ico + 256px PNG
    if target in ("all", "windows"):
        build_windows_ico(dark_full, WINDOWS_DIR / "pawsh.ico")
        render_windows_icon(dark_full, 256).save(
            WINDOWS_DIR / "pawsh-256.png", "PNG", optimize=True
        )
        print(
            f"Built {WINDOWS_DIR / 'pawsh.ico'} ({(WINDOWS_DIR / 'pawsh.ico').stat().st_size:,} bytes, "
            f"{len(WINDOWS_ICO_SIZES)} frames: {', '.join(str(s) for s in WINDOWS_ICO_SIZES)}px)"
        )

    # 4. Linux Freedesktop 896x896 squircle hicolor PNGs (16..512) + scalable SVG
    if target in ("all", "linux"):
        linux_im = render_squircle_tile(
            dark_full,
            tile_half=448.0,
            zoom=1.0,
            with_shadow=False,
            rim_rgba=(147, 197, 253, 96),
            rim_width=3.5,
        )
        hicolor = LINUX_DIR / "hicolor"
        for sz in (16, 24, 32, 48, 64, 128, 256, 512):
            out_png = hicolor / f"{sz}x{sz}" / "apps" / "pawsh.png"
            out_png.parent.mkdir(parents=True, exist_ok=True)
            linux_im.resize((sz, sz), Image.Resampling.LANCZOS).save(out_png, "PNG", optimize=True)

        png_512 = linux_im.resize((512, 512), Image.Resampling.LANCZOS)
        write_embedded_svg(png_512, LINUX_DIR / "pawsh.svg")
        shutil.copy2(LINUX_DIR / "pawsh.svg", hicolor / "scalable" / "apps" / "pawsh.svg")
        print(f"Built Linux hicolor PNGs (16..512) + scalable SVG under {hicolor}")


if __name__ == "__main__":
    main()
