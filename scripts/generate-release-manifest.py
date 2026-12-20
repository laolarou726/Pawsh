#!/usr/bin/env python3
"""Generate SHA256SUMS.txt, release-manifest.json, and Markdown download table for Pawsh releases."""

from __future__ import annotations

import argparse
import hashlib
import json
import sys
from pathlib import Path
from typing import Any


def build_expected_assets(version: str) -> list[dict[str, Any]]:
    """Return the canonical 14-asset matrix contract shared with laolarou_blog."""
    return [
        # macOS (2)
        {
            "os": "macos",
            "arch": "arm64",
            "target": "aarch64-apple-darwin",
            "format": "dmg",
            "filename": f"Pawsh-{version}-macos-arm64.dmg",
            "primary": True,
        },
        {
            "os": "macos",
            "arch": "x86_64",
            "target": "x86_64-apple-darwin",
            "format": "dmg",
            "filename": f"Pawsh-{version}-macos-x86_64.dmg",
            "primary": True,
        },
        # Windows (4)
        {
            "os": "windows",
            "arch": "x86_64",
            "target": "x86_64-pc-windows-msvc",
            "format": "exe",
            "filename": f"Pawsh-{version}-windows-x86_64-setup.exe",
            "primary": True,
        },
        {
            "os": "windows",
            "arch": "x86_64",
            "target": "x86_64-pc-windows-msvc",
            "format": "zip",
            "filename": f"Pawsh-{version}-windows-x86_64.zip",
            "primary": False,
        },
        {
            "os": "windows",
            "arch": "arm64",
            "target": "aarch64-pc-windows-msvc",
            "format": "exe",
            "filename": f"Pawsh-{version}-windows-arm64-setup.exe",
            "primary": True,
        },
        {
            "os": "windows",
            "arch": "arm64",
            "target": "aarch64-pc-windows-msvc",
            "format": "zip",
            "filename": f"Pawsh-{version}-windows-arm64.zip",
            "primary": False,
        },
        # Linux (8)
        {
            "os": "linux",
            "arch": "x86_64",
            "target": "x86_64-unknown-linux-gnu",
            "format": "appimage",
            "filename": f"Pawsh-{version}-linux-x86_64.AppImage",
            "primary": True,
        },
        {
            "os": "linux",
            "arch": "x86_64",
            "target": "x86_64-unknown-linux-gnu",
            "format": "deb",
            "filename": f"Pawsh-{version}-linux-x86_64.deb",
            "primary": False,
        },
        {
            "os": "linux",
            "arch": "x86_64",
            "target": "x86_64-unknown-linux-gnu",
            "format": "rpm",
            "filename": f"Pawsh-{version}-linux-x86_64.rpm",
            "primary": False,
        },
        {
            "os": "linux",
            "arch": "x86_64",
            "target": "x86_64-unknown-linux-gnu",
            "format": "tar.gz",
            "filename": f"Pawsh-{version}-linux-x86_64.tar.gz",
            "primary": False,
        },
        {
            "os": "linux",
            "arch": "arm64",
            "target": "aarch64-unknown-linux-gnu",
            "format": "appimage",
            "filename": f"Pawsh-{version}-linux-arm64.AppImage",
            "primary": True,
        },
        {
            "os": "linux",
            "arch": "arm64",
            "target": "aarch64-unknown-linux-gnu",
            "format": "deb",
            "filename": f"Pawsh-{version}-linux-arm64.deb",
            "primary": False,
        },
        {
            "os": "linux",
            "arch": "arm64",
            "target": "aarch64-unknown-linux-gnu",
            "format": "rpm",
            "filename": f"Pawsh-{version}-linux-arm64.rpm",
            "primary": False,
        },
        {
            "os": "linux",
            "arch": "arm64",
            "target": "aarch64-unknown-linux-gnu",
            "format": "tar.gz",
            "filename": f"Pawsh-{version}-linux-arm64.tar.gz",
            "primary": False,
        },
    ]


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def format_size(num_bytes: int) -> str:
    if num_bytes < 1024:
        return f"{num_bytes} B"
    if num_bytes < 1024 * 1024:
        return f"{num_bytes / 1024:.1f} KB"
    return f"{num_bytes / (1024 * 1024):.2f} MB"


def parse_bool(raw: str) -> bool:
    return raw.strip().lower() in {"1", "true", "yes"}


def render_markdown(
    version: str,
    tag: str,
    release_url: str,
    checksums_url: str,
    assets: list[dict[str, Any]],
) -> str:
    def section(title: str, os_id: str) -> str:
        rows = [
            f"### {title}",
            "",
            "| Architecture | Format | File | Size | SHA-256 (prefix) |",
            "| :--- | :--- | :--- | ---: | :--- |",
        ]
        for asset in assets:
            if asset["os"] != os_id:
                continue
            arch_label = (
                "Apple Silicon (`arm64`)"
                if os_id == "macos" and asset["arch"] == "arm64"
                else "Intel (`x86_64`)"
                if os_id == "macos"
                else "`arm64`"
                if asset["arch"] == "arm64"
                else "`x86_64`"
            )
            fmt = f"`.{asset['format']}`"
            link = f"[{asset['filename']}]({asset['url']})"
            size_str = format_size(asset["size"])
            sha_short = f"`{asset['sha256'][:12]}…`"
            rows.append(f"| {arch_label} | {fmt} | {link} | {size_str} | {sha_short} |")
        rows.append("")
        return "\n".join(rows)

    lines = [
        f"## Downloads — Pawsh `{tag}`",
        "",
        f"Prebuilt binaries for macOS, Windows, and Linux (`x86_64` & `arm64`). Full release page: {release_url}",
        "",
        section("macOS", "macos"),
        section("Windows", "windows"),
        section("Linux", "linux"),
        "### Verification",
        "",
        f"- Checksums: [`SHA256SUMS.txt`]({checksums_url})",
        "- macOS (if Gatekeeper blocks an ad-hoc signed app): `xattr -cr /Applications/Pawsh.app`",
        "- Linux AppImage: `chmod +x Pawsh-" + version + "-linux-*.AppImage && ./Pawsh-" + version + "-linux-*.AppImage`",
        "",
        "```bash",
        "sha256sum -c SHA256SUMS.txt --ignore-missing",
        "```",
        "",
    ]
    return "\n".join(lines)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dist-dir", required=True, help="Directory containing built release assets")
    parser.add_argument("--version", required=True, help="SemVer version without leading v (e.g. 0.1.0)")
    parser.add_argument("--tag", required=True, help="Git release tag (e.g. v0.1.0)")
    parser.add_argument("--repo", default="laolarou726/Pawsh", help="GitHub owner/repo")
    parser.add_argument("--prerelease", default="false", help="Whether this release is a prerelease")
    parser.add_argument("--published-at", required=True, help="ISO-8601 UTC timestamp")
    parser.add_argument("--notes-out", help="Optional path to write Markdown downloads table")
    args = parser.parse_args()

    dist_dir = Path(args.dist_dir)
    if not dist_dir.is_dir():
        print(f"Error: dist directory does not exist: {dist_dir}", file=sys.stderr)
        return 1

    expected = build_expected_assets(args.version)
    missing = [item["filename"] for item in expected if not (dist_dir / item["filename"]).is_file()]
    if missing:
        print("Error: missing expected release assets:", file=sys.stderr)
        for name in missing:
            print(f"  - {name}", file=sys.stderr)
        return 1

    release_url = f"https://github.com/{args.repo}/releases/tag/{args.tag}"
    download_base = f"https://github.com/{args.repo}/releases/download/{args.tag}"
    checksums_url = f"{download_base}/SHA256SUMS.txt"

    manifest_assets: list[dict[str, Any]] = []
    for item in expected:
        asset_path = dist_dir / item["filename"]
        size = asset_path.stat().st_size
        digest = sha256_file(asset_path)
        manifest_assets.append(
            {
                **item,
                "size": size,
                "sha256": digest,
                "url": f"{download_base}/{item['filename']}",
            }
        )

    # Write sorted SHA256SUMS.txt
    sums_lines = [
        f"{asset['sha256']}  {asset['filename']}"
        for asset in sorted(manifest_assets, key=lambda a: a["filename"])
    ]
    sums_path = dist_dir / "SHA256SUMS.txt"
    sums_path.write_text("\n".join(sums_lines) + "\n", encoding="utf-8", newline="\n")

    # Write release-manifest.json
    manifest = {
        "schemaVersion": 1,
        "name": "Pawsh",
        "version": args.version,
        "tag": args.tag,
        "prerelease": parse_bool(args.prerelease),
        "publishedAt": args.published_at,
        "releaseUrl": release_url,
        "checksumsUrl": checksums_url,
        "assets": manifest_assets,
    }
    manifest_path = dist_dir / "release-manifest.json"
    manifest_path.write_text(
        json.dumps(manifest, indent=2) + "\n", encoding="utf-8", newline="\n"
    )

    if args.notes_out:
        notes_path = Path(args.notes_out)
        notes_path.parent.mkdir(parents=True, exist_ok=True)
        notes_path.write_text(
            render_markdown(args.version, args.tag, release_url, checksums_url, manifest_assets),
            encoding="utf-8",
            newline="\n",
        )

    print(f"Verified {len(manifest_assets)} assets and wrote {sums_path.name}, {manifest_path.name}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
