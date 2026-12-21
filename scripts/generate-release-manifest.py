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
    *,
    notes_doc: dict[str, Any] | None = None,
    manifest_url: str | None = None,
    release_notes_url: str | None = None,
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

    header_lines: list[str] = []
    if notes_doc is not None:
        current = notes_doc.get("current") or {}
        notes_map = current.get("notes") or {}
        en_notes = str(notes_map.get("en") or "").strip()
        zh_notes = str(notes_map.get("zh-CN") or "").strip()
        compare_url = current.get("compareUrl")
        prev_tag = current.get("previousTag")

        if en_notes or zh_notes:
            header_lines.extend(
                [
                    f"## What's New in Pawsh `{tag}`",
                    "",
                    "<!-- pawsh:notes:en:start -->",
                    en_notes or zh_notes,
                    "<!-- pawsh:notes:en:end -->",
                    "",
                ]
            )
            if zh_notes and zh_notes != en_notes:
                header_lines.extend(
                    [
                        "<details>",
                        "<summary>简体中文更新日志 / Release Notes (zh-CN)</summary>",
                        "",
                        "<!-- pawsh:notes:zh-CN:start -->",
                        zh_notes,
                        "<!-- pawsh:notes:zh-CN:end -->",
                        "",
                        "</details>",
                        "",
                    ]
                )
            if compare_url:
                label = f"{prev_tag}...{tag}" if prev_tag else tag
                header_lines.extend(
                    [
                        f"**Full Changelog**: [`{label}`]({compare_url})",
                        "",
                    ]
                )
            header_lines.extend(["---", ""])

    verification_items = [
        f"- Checksums: [`SHA256SUMS.txt`]({checksums_url})",
    ]
    if manifest_url and release_notes_url:
        verification_items.append(
            f"- Metadata: [`release-manifest.json`]({manifest_url}) · [`release-notes.json`]({release_notes_url})"
        )
    elif manifest_url:
        verification_items.append(
            f"- Metadata: [`release-manifest.json`]({manifest_url})"
        )
    verification_items.extend(
        [
            "- macOS (if Gatekeeper blocks an ad-hoc signed app): `xattr -cr /Applications/Pawsh.app`",
            "- Linux AppImage: `chmod +x Pawsh-" + version + "-linux-*.AppImage && ./Pawsh-" + version + "-linux-*.AppImage`",
        ]
    )

    lines = [
        *header_lines,
        f"## Downloads — Pawsh `{tag}`",
        "",
        f"Prebuilt binaries for macOS, Windows, and Linux (`x86_64` & `arm64`). Full release page: {release_url}",
        "",
        section("macOS", "macos"),
        section("Windows", "windows"),
        section("Linux", "linux"),
        "### Verification",
        "",
        *verification_items,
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
    parser.add_argument(
        "--release-notes-json",
        help="Optional release-notes.json produced by extract-release-notes.py",
    )
    parser.add_argument("--notes-out", help="Optional path to write Markdown release body")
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
    manifest_url = f"{download_base}/release-manifest.json"
    release_notes_url: str | None = None

    notes_doc: dict[str, Any] | None = None
    if args.release_notes_json:
        notes_input_path = Path(args.release_notes_json)
        if not notes_input_path.is_file():
            print(
                f"Error: release notes JSON does not exist: {notes_input_path}",
                file=sys.stderr,
            )
            return 1
        notes_doc = json.loads(notes_input_path.read_text(encoding="utf-8"))
        notes_doc["generatedAt"] = args.published_at
        notes_doc["latestVersion"] = args.version
        notes_doc["latestTag"] = args.tag
        current_meta = notes_doc.setdefault("current", {})
        current_meta["version"] = args.version
        current_meta["tag"] = args.tag
        current_meta["prerelease"] = parse_bool(args.prerelease)
        current_meta["releaseUrl"] = release_url
        release_notes_url = f"{download_base}/release-notes.json"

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

    # Write sorted SHA256SUMS.txt (strictly the 14 binary release assets)
    sums_lines = [
        f"{asset['sha256']}  {asset['filename']}"
        for asset in sorted(manifest_assets, key=lambda a: a["filename"])
    ]
    sums_path = dist_dir / "SHA256SUMS.txt"
    sums_path.write_text("\n".join(sums_lines) + "\n", encoding="utf-8", newline="\n")

    # Write release-notes.json companion archive if provided
    written_files = [sums_path.name]
    if notes_doc is not None:
        archive_path = dist_dir / "release-notes.json"
        archive_path.write_text(
            json.dumps(notes_doc, indent=2, ensure_ascii=False) + "\n",
            encoding="utf-8",
            newline="\n",
        )
        written_files.append(archive_path.name)

    # Write release-manifest.json (keep schemaVersion=1 for backward compatibility)
    manifest: dict[str, Any] = {
        "schemaVersion": 1,
        "name": "Pawsh",
        "version": args.version,
        "tag": args.tag,
        "prerelease": parse_bool(args.prerelease),
        "publishedAt": args.published_at,
        "releaseUrl": release_url,
        "checksumsUrl": checksums_url,
    }
    if notes_doc is not None:
        current_meta = notes_doc.get("current") or {}
        notes_map = current_meta.get("notes") or {}
        summary_map = current_meta.get("summary") or {}
        en_notes = str(notes_map.get("en") or "").strip()
        zh_notes = str(notes_map.get("zh-CN") or en_notes).strip()
        en_summary = str(summary_map.get("en") or "").strip()
        zh_summary = str(summary_map.get("zh-CN") or en_summary).strip()
        manifest["releaseNotesUrl"] = release_notes_url
        if current_meta.get("compareUrl"):
            manifest["compareUrl"] = current_meta["compareUrl"]
        manifest["releaseNotes"] = en_notes
        manifest["releaseNotesI18n"] = {
            "en": en_notes,
            "zh-CN": zh_notes,
        }
        manifest["summary"] = en_summary
        manifest["summaryI18n"] = {
            "en": en_summary,
            "zh-CN": zh_summary,
        }
    manifest["assets"] = manifest_assets

    manifest_path = dist_dir / "release-manifest.json"
    manifest_path.write_text(
        json.dumps(manifest, indent=2, ensure_ascii=False) + "\n",
        encoding="utf-8",
        newline="\n",
    )
    written_files.append(manifest_path.name)

    if args.notes_out:
        notes_path = Path(args.notes_out)
        notes_path.parent.mkdir(parents=True, exist_ok=True)
        notes_path.write_text(
            render_markdown(
                args.version,
                args.tag,
                release_url,
                checksums_url,
                manifest_assets,
                notes_doc=notes_doc,
                manifest_url=manifest_url,
                release_notes_url=release_notes_url,
            ),
            encoding="utf-8",
            newline="\n",
        )

    print(
        f"Verified {len(manifest_assets)} assets and wrote {', '.join(written_files)}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
