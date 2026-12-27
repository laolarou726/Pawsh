#!/usr/bin/env python3
"""Generate release manifests for Homebrew Cask, Winget, Scoop, AUR, and Flatpak.

Pure Python standard library only (zero third-party dependencies).
Produces deterministic UTF-8 (LF) release manifests from a version, GitHub repo,
and SHA-256 checksums (read from SHA256SUMS.txt, release-manifest.json, or CLI flags).
"""

from __future__ import annotations

import argparse
import gzip
import io
import json
import re
import sys
import tarfile
from dataclasses import dataclass
from datetime import datetime, timezone
from pathlib import Path
from typing import Any
from xml.sax.saxutils import escape as xml_escape

DEFAULT_REPO = "laolarou726/Pawsh"
DEFAULT_HOMEPAGE = "https://pawsh.larou.io"
DEFAULT_WINGET_ID = "Pawsh.Pawsh"
WINGET_MANIFEST_VERSION = "1.28.0"
FLATPAK_APP_ID = "io.github.pawsh.Pawsh"
INNO_PRODUCT_CODE = "{B3C7F8E2-4D91-4A6F-8E3B-9F2C6D1A5B7E}_is1"
PLACEHOLDER_SHA256 = "0" * 64

SEMVER_RE = re.compile(r"^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$")
REPO_RE = re.compile(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$")
DATE_RE = re.compile(r"^\d{4}-\d{2}-\d{2}$")
SHA256_RE = re.compile(r"^[0-9a-fA-F]{64}$")
WINGET_ID_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_-]*(\.[A-Za-z0-9][A-Za-z0-9_-]*)+$")

ASSET_KEYS: tuple[tuple[str, str], ...] = (
    ("macos_arm64_dmg", "Pawsh-{version}-macos-arm64.dmg"),
    ("macos_x86_64_dmg", "Pawsh-{version}-macos-x86_64.dmg"),
    ("windows_x86_64_setup", "Pawsh-{version}-windows-x86_64-setup.exe"),
    ("windows_arm64_setup", "Pawsh-{version}-windows-arm64-setup.exe"),
    ("windows_x86_64_zip", "Pawsh-{version}-windows-x86_64.zip"),
    ("windows_arm64_zip", "Pawsh-{version}-windows-arm64.zip"),
    ("linux_x86_64_targz", "Pawsh-{version}-linux-x86_64.tar.gz"),
    ("linux_arm64_targz", "Pawsh-{version}-linux-arm64.tar.gz"),
)


@dataclass(frozen=True)
class AssetChecksums:
    macos_arm64_dmg: str
    macos_x86_64_dmg: str
    windows_x86_64_setup: str
    windows_arm64_setup: str
    windows_x86_64_zip: str
    windows_arm64_zip: str
    linux_x86_64_targz: str
    linux_arm64_targz: str


@dataclass(frozen=True)
class ManifestContext:
    version: str
    tag: str
    repo: str
    release_date: str
    checksums: AssetChecksums
    winget_id: str = DEFAULT_WINGET_ID
    homepage: str = DEFAULT_HOMEPAGE
    is_template: bool = False

    @property
    def download_base(self) -> str:
        return f"https://github.com/{self.repo}/releases/download/{self.tag}"

    @property
    def release_url(self) -> str:
        return f"https://github.com/{self.repo}/releases/tag/{self.tag}"

    @property
    def issues_url(self) -> str:
        return f"https://github.com/{self.repo}/issues"

    @property
    def repo_url(self) -> str:
        return f"https://github.com/{self.repo}"

    @property
    def license_url(self) -> str:
        return f"https://github.com/{self.repo}/blob/main/LICENSE"


def validate_sha256(digest: str, label: str, *, allow_placeholders: bool = False) -> str:
    cleaned = digest.strip().lower()
    if not SHA256_RE.match(cleaned):
        raise ValueError(f"Invalid SHA-256 digest for {label}: {digest!r}")
    if not allow_placeholders and cleaned == PLACEHOLDER_SHA256:
        raise ValueError(
            f"Placeholder all-zero SHA-256 is not allowed for {label} without --allow-placeholder-checksums"
        )
    return cleaned


def parse_checksums_file(text: str) -> dict[str, str]:
    """Parse GNU sha256sum / SHA256SUMS.txt lines into {filename: sha256_lower}."""
    result: dict[str, str] = {}
    for line_no, raw in enumerate(text.splitlines(), start=1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        match = re.match(r"^([0-9a-fA-F]{64})\s+\*?(.+?)\s*$", line)
        if not match:
            raise ValueError(f"Malformed checksum line {line_no}: {raw!r}")
        digest = match.group(1).lower()
        filename = Path(match.group(2).strip()).name
        result[filename] = digest
    return result


def parse_release_manifest_json(text: str) -> dict[str, str]:
    """Extract {filename: sha256_lower} from Pawsh release-manifest.json."""
    doc = json.loads(text)
    assets = doc.get("assets")
    if not isinstance(assets, list):
        raise ValueError("release-manifest.json is missing 'assets' list")
    result: dict[str, str] = {}
    for item in assets:
        if not isinstance(item, dict):
            continue
        filename = item.get("filename")
        sha256 = item.get("sha256")
        if isinstance(filename, str) and isinstance(sha256, str):
            result[Path(filename).name] = sha256.strip().lower()
    return result


def resolve_asset_checksums(
    version: str,
    *,
    file_checksums: dict[str, str] | None = None,
    overrides: dict[str, str] | None = None,
    allow_placeholders: bool = False,
) -> AssetChecksums:
    """Resolve and validate the 8 release asset SHA-256 digests."""
    by_filename = dict(file_checksums or {})
    explicit = dict(overrides or {})
    resolved: dict[str, str] = {}
    missing: list[str] = []

    for key, template in ASSET_KEYS:
        filename = template.format(version=version)
        raw = explicit.get(key) or explicit.get(filename) or by_filename.get(filename)
        if not raw:
            if allow_placeholders:
                raw = PLACEHOLDER_SHA256
            else:
                missing.append(f"{key} ({filename})")
                continue
        resolved[key] = validate_sha256(
            raw, f"{key} ({filename})", allow_placeholders=allow_placeholders
        )

    if missing:
        raise ValueError("Missing SHA-256 checksums for: " + ", ".join(missing))

    return AssetChecksums(**resolved)


def render_homebrew_cask(ctx: ManifestContext) -> str:
    tag_segment = (
        "v#{version}" if ctx.tag == f"v{ctx.version}" else ctx.tag
    )
    template_note = (
        "# Template manifest — release CI replaces SHA-256 checksums from SHA256SUMS.txt.\n"
        if ctx.is_template
        else f"# Generated by scripts/generate-package-manifests.py for Pawsh {ctx.tag}.\n"
    )
    return (
        f"{template_note}"
        'cask "pawsh" do\n'
        '  arch arm: "arm64", intel: "x86_64"\n'
        "\n"
        f'  version "{ctx.version}"\n'
        f'  sha256 arm:   "{ctx.checksums.macos_arm64_dmg}",\n'
        f'         intel: "{ctx.checksums.macos_x86_64_dmg}"\n'
        "\n"
        f'  url "https://github.com/{ctx.repo}/releases/download/{tag_segment}/Pawsh-#{{version}}-macos-#{{arch}}.dmg",\n'
        f'      verified: "github.com/{ctx.repo}/"\n'
        '  name "Pawsh"\n'
        '  desc "High-performance GPU terminal emulator and pure-Rust SSH workstation"\n'
        f'  homepage "{ctx.homepage}"\n'
        "\n"
        "  livecheck do\n"
        "    url :url\n"
        "    strategy :github_latest\n"
        "  end\n"
        "\n"
        '  depends_on macos: ">= :sonoma"\n'
        "\n"
        '  app "Pawsh.app"\n'
        '  binary "#{appdir}/Pawsh.app/Contents/MacOS/pawsh"\n'
        "\n"
        "  zap trash: [\n"
        '    "~/Library/Application Support/pawsh",\n'
        '    "~/Library/Caches/dev.pawsh.Pawsh",\n'
        '    "~/Library/Preferences/dev.pawsh.Pawsh.plist",\n'
        '    "~/Library/Saved Application State/dev.pawsh.Pawsh.savedState",\n'
        '    "~/Library/Services/New Pawsh Tab at Folder.workflow",\n'
        "  ]\n"
        "\n"
        "  caveats <<~EOS\n"
        "    Pawsh is currently ad-hoc signed rather than Apple-notarized.\n"
        "    If macOS Gatekeeper blocks the first launch, allow it in System Settings\n"
        "    → Privacy & Security, or clear the quarantine attribute:\n"
        '      xattr -dr com.apple.quarantine "#{appdir}/Pawsh.app"\n'
        "  EOS\n"
        "end\n"
    )


def _yaml_safe_sha(val: str) -> str:
    # Quote hex digests that YAML 1.1/1.2 would otherwise parse as int or float (e.g. all-digit or 123e45).
    if re.fullmatch(r"[0-9]+([eE][0-9]+)?", val):
        return f"'{val}'"
    return val


def render_winget_manifests(ctx: ManifestContext) -> dict[str, str]:
    header = (
        "# Template manifest — release CI replaces SHA-256 checksums from SHA256SUMS.txt."
        if ctx.is_template
        else f"# Generated by scripts/generate-package-manifests.py for Pawsh {ctx.tag}."
    )
    pkg_id = ctx.winget_id
    x64_url = f"{ctx.download_base}/Pawsh-{ctx.version}-windows-x86_64-setup.exe"
    arm64_url = f"{ctx.download_base}/Pawsh-{ctx.version}-windows-arm64-setup.exe"

    version_yaml = (
        f"{header}\n"
        f"# yaml-language-server: $schema=https://aka.ms/winget-manifest.version.{WINGET_MANIFEST_VERSION}.schema.json\n"
        "\n"
        f"PackageIdentifier: {pkg_id}\n"
        f"PackageVersion: {ctx.version}\n"
        "DefaultLocale: en-US\n"
        "ManifestType: version\n"
        f"ManifestVersion: {WINGET_MANIFEST_VERSION}\n"
    )

    installer_yaml = (
        f"{header}\n"
        f"# yaml-language-server: $schema=https://aka.ms/winget-manifest.installer.{WINGET_MANIFEST_VERSION}.schema.json\n"
        "\n"
        f"PackageIdentifier: {pkg_id}\n"
        f"PackageVersion: {ctx.version}\n"
        "Platform:\n"
        "  - Windows.Desktop\n"
        "MinimumOSVersion: 10.0.17763.0\n"
        "InstallerType: inno\n"
        "Scope: user\n"
        "InstallModes:\n"
        "  - interactive\n"
        "  - silent\n"
        "  - silentWithProgress\n"
        "UpgradeBehavior: install\n"
        "Commands:\n"
        "  - pawsh\n"
        f"ReleaseDate: {ctx.release_date}\n"
        "Installers:\n"
        "  - Architecture: x64\n"
        f"    InstallerUrl: {x64_url}\n"
        f"    InstallerSha256: {_yaml_safe_sha(ctx.checksums.windows_x86_64_setup.upper())}\n"
        f"    ProductCode: '{INNO_PRODUCT_CODE}'\n"
        "    AppsAndFeaturesEntries:\n"
        "      - DisplayName: Pawsh (x86_64)\n"
        f"        DisplayVersion: {ctx.version}\n"
        f"        ProductCode: '{INNO_PRODUCT_CODE}'\n"
        "  - Architecture: arm64\n"
        f"    InstallerUrl: {arm64_url}\n"
        f"    InstallerSha256: {_yaml_safe_sha(ctx.checksums.windows_arm64_setup.upper())}\n"
        f"    ProductCode: '{INNO_PRODUCT_CODE}'\n"
        "    AppsAndFeaturesEntries:\n"
        "      - DisplayName: Pawsh (arm64)\n"
        f"        DisplayVersion: {ctx.version}\n"
        f"        ProductCode: '{INNO_PRODUCT_CODE}'\n"
        "ManifestType: installer\n"
        f"ManifestVersion: {WINGET_MANIFEST_VERSION}\n"
    )

    locale_en_yaml = (
        f"{header}\n"
        f"# yaml-language-server: $schema=https://aka.ms/winget-manifest.defaultLocale.{WINGET_MANIFEST_VERSION}.schema.json\n"
        "\n"
        f"PackageIdentifier: {pkg_id}\n"
        f"PackageVersion: {ctx.version}\n"
        "PackageLocale: en-US\n"
        "Publisher: Pawsh Contributors\n"
        f"PublisherUrl: {ctx.homepage}\n"
        f"PublisherSupportUrl: {ctx.issues_url}\n"
        "Author: Pawsh Contributors\n"
        "PackageName: Pawsh\n"
        f"PackageUrl: {ctx.homepage}\n"
        "License: MIT\n"
        f"LicenseUrl: {ctx.license_url}\n"
        "Copyright: Copyright (c) 2026 Pawsh Contributors\n"
        "ShortDescription: High-performance GPU terminal emulator and pure-Rust SSH workstation.\n"
        "Description: >-\n"
        "  Pawsh is a modular, cross-platform GPU-accelerated terminal emulator and\n"
        "  pure-Rust SSH workstation built with Rust and GPUI 0.3, featuring zero-overhead\n"
        "  toggleable plugins, SFTP/SCP, tunnels, split panes, command blocks, and native\n"
        "  bilingual (English / Simplified Chinese) localization.\n"
        "Moniker: pawsh\n"
        "Tags:\n"
        "  - terminal\n"
        "  - terminal-emulator\n"
        "  - ssh\n"
        "  - sftp\n"
        "  - rust\n"
        "  - gpu\n"
        "  - shell\n"
        "  - cli\n"
        f"ReleaseNotesUrl: {ctx.release_url}\n"
        "ManifestType: defaultLocale\n"
        f"ManifestVersion: {WINGET_MANIFEST_VERSION}\n"
    )

    locale_zh_yaml = (
        f"{header}\n"
        f"# yaml-language-server: $schema=https://aka.ms/winget-manifest.locale.{WINGET_MANIFEST_VERSION}.schema.json\n"
        "\n"
        f"PackageIdentifier: {pkg_id}\n"
        f"PackageVersion: {ctx.version}\n"
        "PackageLocale: zh-CN\n"
        "Publisher: Pawsh Contributors\n"
        f"PublisherUrl: {ctx.homepage}\n"
        f"PublisherSupportUrl: {ctx.issues_url}\n"
        "Author: Pawsh Contributors\n"
        "PackageName: Pawsh\n"
        f"PackageUrl: {ctx.homepage}\n"
        "License: MIT\n"
        f"LicenseUrl: {ctx.license_url}\n"
        "Copyright: Copyright (c) 2026 Pawsh Contributors\n"
        "ShortDescription: 基于 Rust + GPUI 构建的高性能 GPU 终端模拟器与纯 Rust SSH 工作台。\n"
        "Description: >-\n"
        "  Pawsh 是一款模块化、跨平台的 GPU 加速终端模拟器与纯 Rust SSH 工作台，\n"
        "  采用零开销可开关微内核插件架构，内置 SFTP/SCP、端口转发隧道、分屏窗格、\n"
        "  命令块与中英双语界面。\n"
        "Tags:\n"
        "  - terminal\n"
        "  - 终端\n"
        "  - ssh\n"
        "  - sftp\n"
        "  - rust\n"
        "  - gpu\n"
        f"ReleaseNotesUrl: {ctx.release_url}\n"
        "ManifestType: locale\n"
        f"ManifestVersion: {WINGET_MANIFEST_VERSION}\n"
    )

    return {
        f"winget/{pkg_id}.yaml": version_yaml,
        f"winget/{pkg_id}.installer.yaml": installer_yaml,
        f"winget/{pkg_id}.locale.en-US.yaml": locale_en_yaml,
        f"winget/{pkg_id}.locale.zh-CN.yaml": locale_zh_yaml,
    }


def render_scoop_manifest(ctx: ManifestContext) -> str:
    manifest: dict[str, Any] = {
        "$schema": "https://raw.githubusercontent.com/ScoopInstaller/Scoop/master/schema.json",
        "version": ctx.version,
        "description": "High-performance GPU terminal emulator and pure-Rust SSH workstation",
        "homepage": ctx.homepage,
        "license": {
            "identifier": "MIT",
            "url": ctx.license_url,
        },
        "architecture": {
            "64bit": {
                "url": f"{ctx.download_base}/Pawsh-{ctx.version}-windows-x86_64.zip",
                "hash": ctx.checksums.windows_x86_64_zip,
            },
            "arm64": {
                "url": f"{ctx.download_base}/Pawsh-{ctx.version}-windows-arm64.zip",
                "hash": ctx.checksums.windows_arm64_zip,
            },
        },
        "bin": "pawsh.exe",
        "shortcuts": [
            ["pawsh.exe", "Pawsh"],
        ],
        "checkver": {
            "github": ctx.repo_url,
        },
        "autoupdate": {
            "architecture": {
                "64bit": {
                    "url": f"https://github.com/{ctx.repo}/releases/download/v$version/Pawsh-$version-windows-x86_64.zip",
                },
                "arm64": {
                    "url": f"https://github.com/{ctx.repo}/releases/download/v$version/Pawsh-$version-windows-arm64.zip",
                },
            },
            "hash": {
                "url": "$baseurl/SHA256SUMS.txt",
            },
        },
    }
    return json.dumps(manifest, indent=2, ensure_ascii=False) + "\n"


def _aur_pkgver(version: str) -> str:
    # Arch Linux makepkg prohibits hyphens in pkgver.
    return version.replace("-", "_")


def render_aur_pkgbuild(ctx: ManifestContext) -> str:
    pkgver = _aur_pkgver(ctx.version)
    upstream_line = ""
    ver_ref = "${pkgver}"
    if pkgver != ctx.version:
        upstream_line = f"_upstream_ver={ctx.version}\n"
        ver_ref = "${_upstream_ver}"
    tag_ref = f"v{ver_ref}" if ctx.tag == f"v{ctx.version}" else ctx.tag
    note = (
        "# Template PKGBUILD — release CI replaces SHA-256 checksums from SHA256SUMS.txt.\n"
        if ctx.is_template
        else f"# Generated by scripts/generate-package-manifests.py for Pawsh {ctx.tag}.\n"
    )
    return (
        "# Maintainer: Pawsh Contributors <pawsh@larou.io>\n"
        f"{note}"
        "pkgname=pawsh-bin\n"
        f"pkgver={pkgver}\n"
        f"{upstream_line}"
        "pkgrel=1\n"
        'pkgdesc="High-performance GPU terminal emulator and pure-Rust SSH workstation"\n'
        "arch=('x86_64' 'aarch64')\n"
        f'url="{ctx.homepage}"\n'
        "license=('MIT')\n"
        "depends=(\n"
        "  'fontconfig'\n"
        "  'freetype2'\n"
        "  'libxkbcommon'\n"
        "  'libxkbcommon-x11'\n"
        "  'libxcb'\n"
        "  'wayland'\n"
        ")\n"
        "optdepends=(\n"
        "  'vulkan-icd-loader: Vulkan GPU acceleration'\n"
        "  'libsecret: Linux Secret Service SSH credential vault'\n"
        ")\n"
        "provides=('pawsh')\n"
        "conflicts=('pawsh')\n"
        "options=('!strip')\n"
        f'source_x86_64=("Pawsh-{ver_ref}-linux-x86_64.tar.gz::https://github.com/{ctx.repo}/releases/download/{tag_ref}/Pawsh-{ver_ref}-linux-x86_64.tar.gz")\n'
        f'source_aarch64=("Pawsh-{ver_ref}-linux-arm64.tar.gz::https://github.com/{ctx.repo}/releases/download/{tag_ref}/Pawsh-{ver_ref}-linux-arm64.tar.gz")\n'
        f"sha256sums_x86_64=('{ctx.checksums.linux_x86_64_targz}')\n"
        f"sha256sums_aarch64=('{ctx.checksums.linux_arm64_targz}')\n"
        "\n"
        "package() {\n"
        "  local _arch_dir\n"
        '  if [[ "$CARCH" == "aarch64" ]]; then\n'
        f'    _arch_dir="pawsh-{ver_ref}-linux-arm64"\n'
        "  else\n"
        f'    _arch_dir="pawsh-{ver_ref}-linux-x86_64"\n'
        "  fi\n"
        '  local _src="${srcdir}/${_arch_dir}"\n'
        "\n"
        '  install -Dm755 "${_src}/bin/pawsh" "${pkgdir}/usr/bin/pawsh"\n'
        '  install -Dm644 "${_src}/share/applications/pawsh.desktop" "${pkgdir}/usr/share/applications/pawsh.desktop"\n'
        '  install -Dm644 "${_src}/share/icons/hicolor/scalable/apps/pawsh.svg" "${pkgdir}/usr/share/icons/hicolor/scalable/apps/pawsh.svg"\n'
        "  for _size in 16x16 24x24 32x32 48x48 64x64 128x128 256x256 512x512; do\n"
        '    install -Dm644 "${_src}/share/icons/hicolor/${_size}/apps/pawsh.png" \\\n'
        '      "${pkgdir}/usr/share/icons/hicolor/${_size}/apps/pawsh.png"\n'
        "  done\n"
        '  install -Dm644 "${_src}/LICENSE" "${pkgdir}/usr/share/licenses/${pkgname}/LICENSE"\n'
        "}\n"
    )


def render_aur_srcinfo(ctx: ManifestContext) -> str:
    pkgver = _aur_pkgver(ctx.version)
    src_x86_64 = (
        f"Pawsh-{ctx.version}-linux-x86_64.tar.gz::"
        f"{ctx.download_base}/Pawsh-{ctx.version}-linux-x86_64.tar.gz"
    )
    src_aarch64 = (
        f"Pawsh-{ctx.version}-linux-arm64.tar.gz::"
        f"{ctx.download_base}/Pawsh-{ctx.version}-linux-arm64.tar.gz"
    )
    return (
        "pkgbase = pawsh-bin\n"
        "\tpkgdesc = High-performance GPU terminal emulator and pure-Rust SSH workstation\n"
        f"\tpkgver = {pkgver}\n"
        "\tpkgrel = 1\n"
        f"\turl = {ctx.homepage}\n"
        "\tarch = x86_64\n"
        "\tarch = aarch64\n"
        "\tlicense = MIT\n"
        "\tdepends = fontconfig\n"
        "\tdepends = freetype2\n"
        "\tdepends = libxkbcommon\n"
        "\tdepends = libxkbcommon-x11\n"
        "\tdepends = libxcb\n"
        "\tdepends = wayland\n"
        "\toptdepends = vulkan-icd-loader: Vulkan GPU acceleration\n"
        "\toptdepends = libsecret: Linux Secret Service SSH credential vault\n"
        "\tprovides = pawsh\n"
        "\tconflicts = pawsh\n"
        "\toptions = !strip\n"
        f"\tsource_x86_64 = {src_x86_64}\n"
        f"\tsha256sums_x86_64 = {ctx.checksums.linux_x86_64_targz}\n"
        f"\tsource_aarch64 = {src_aarch64}\n"
        f"\tsha256sums_aarch64 = {ctx.checksums.linux_arm64_targz}\n"
        "\n"
        "pkgname = pawsh-bin\n"
    )


def render_flatpak_manifest(ctx: ManifestContext) -> str:
    header = (
        "# Template Flatpak manifest — release CI replaces SHA-256 checksums from SHA256SUMS.txt."
        if ctx.is_template
        else f"# Generated by scripts/generate-package-manifests.py for Pawsh {ctx.tag}."
    )
    x86_url = f"{ctx.download_base}/Pawsh-{ctx.version}-linux-x86_64.tar.gz"
    arm_url = f"{ctx.download_base}/Pawsh-{ctx.version}-linux-arm64.tar.gz"
    return (
        f"{header}\n"
        f"id: {FLATPAK_APP_ID}\n"
        "runtime: org.freedesktop.Platform\n"
        "runtime-version: '24.08'\n"
        "sdk: org.freedesktop.Sdk\n"
        "command: pawsh\n"
        "finish-args:\n"
        "  - --share=ipc\n"
        "  - --share=network\n"
        "  - --socket=fallback-x11\n"
        "  - --socket=wayland\n"
        "  - --socket=ssh-auth\n"
        "  - --device=dri\n"
        "  # Least-privilege storage (replaces broad --filesystem=home); file pickers use XDG Portals.\n"
        "  - --filesystem=xdg-config/pawsh:create\n"
        "  - --filesystem=xdg-data/pawsh:create\n"
        "  - --filesystem=xdg-cache/pawsh:create\n"
        "  - --filesystem=~/.ssh:ro\n"
        "  # Host-escape --talk-name=org.freedesktop.Flatpak is intentionally omitted by default.\n"
        "  # Users who want `flatpak-spawn --host` can opt in via:\n"
        f"  #   flatpak override --user --talk-name=org.freedesktop.Flatpak {FLATPAK_APP_ID}\n"
        "  - --talk-name=org.freedesktop.secrets\n"
        "  - --talk-name=org.freedesktop.Notifications\n"
        "  - --talk-name=org.freedesktop.portal.Desktop\n"
        "modules:\n"
        "  - name: pawsh\n"
        "    buildsystem: simple\n"
        "    build-commands:\n"
        "      - install -Dm755 bin/pawsh /app/bin/pawsh\n"
        f"      - install -Dm644 pawsh.desktop /app/share/applications/{FLATPAK_APP_ID}.desktop\n"
        f"      - install -Dm644 {FLATPAK_APP_ID}.metainfo.xml /app/share/metainfo/{FLATPAK_APP_ID}.metainfo.xml\n"
        f"      - install -Dm644 share/icons/hicolor/scalable/apps/pawsh.svg /app/share/icons/hicolor/scalable/apps/{FLATPAK_APP_ID}.svg\n"
        f"      - for s in 16x16 24x24 32x32 48x48 64x64 128x128 256x256 512x512; do install -Dm644 share/icons/hicolor/$s/apps/pawsh.png /app/share/icons/hicolor/$s/apps/{FLATPAK_APP_ID}.png; done\n"
        f"      - install -Dm644 LICENSE /app/share/licenses/{FLATPAK_APP_ID}/LICENSE\n"
        "    sources:\n"
        "      - type: archive\n"
        "        only-arches:\n"
        "          - x86_64\n"
        f"        url: {x86_url}\n"
        f"        sha256: {_yaml_safe_sha(ctx.checksums.linux_x86_64_targz)}\n"
        "        strip-components: 1\n"
        "      - type: archive\n"
        "        only-arches:\n"
        "          - aarch64\n"
        f"        url: {arm_url}\n"
        f"        sha256: {_yaml_safe_sha(ctx.checksums.linux_arm64_targz)}\n"
        "        strip-components: 1\n"
        "      - type: file\n"
        f"        path: {FLATPAK_APP_ID}.metainfo.xml\n"
        "      - type: file\n"
        "        path: pawsh.desktop\n"
    )


def render_flatpak_metainfo(ctx: ManifestContext) -> str:
    ver = xml_escape(ctx.version)
    rel_date = xml_escape(ctx.release_date)
    homepage = xml_escape(ctx.homepage)
    issues = xml_escape(ctx.issues_url)
    repo_url = xml_escape(ctx.repo_url)
    rel_url = xml_escape(ctx.release_url)
    return (
        '<?xml version="1.0" encoding="UTF-8"?>\n'
        '<component type="desktop-application">\n'
        f"  <id>{FLATPAK_APP_ID}</id>\n"
        "  <metadata_license>CC0-1.0</metadata_license>\n"
        "  <project_license>MIT</project_license>\n"
        "  <name>Pawsh</name>\n"
        "  <summary>GPU-accelerated terminal emulator and pure-Rust SSH workstation</summary>\n"
        '  <summary xml:lang="zh-CN">GPU 加速终端模拟器与纯 Rust SSH 工作台</summary>\n'
        '  <developer id="io.larou.pawsh">\n'
        "    <name>Pawsh Contributors</name>\n"
        "  </developer>\n"
        "  <description>\n"
        "    <p>\n"
        "      Pawsh is a high-performance, modular, cross-platform GPU terminal emulator\n"
        "      and pure-Rust SSH workstation built with Rust and GPUI 0.3.\n"
        "    </p>\n"
        "    <p>\n"
        "      Every non-core capability—SSH, SFTP, SCP, port-forwarding tunnels, split\n"
        "      panes, command palette, broadcast, OSC 133 command blocks, IntelliSense,\n"
        "      output highlighting, telemetry, themes, acrylic backdrop, environment\n"
        "      isolation, and cloud sync—is an independently toggleable built-in plugin.\n"
        "    </p>\n"
        '    <p xml:lang="zh-CN">\n'
        "      Pawsh 是基于 Rust 与 GPUI 0.3 构建的高性能、模块化、跨平台 GPU 终端模拟器与纯 Rust SSH 工作台，\n"
        "      内置 SSH、SFTP/SCP、端口转发隧道、分屏窗格、命令面板、OSC 133 命令块、智能补全、输出高亮与实时系统监控等可独立开关的微内核插件。\n"
        "    </p>\n"
        "  </description>\n"
        f'  <launchable type="desktop-id">{FLATPAK_APP_ID}.desktop</launchable>\n'
        f'  <url type="homepage">{homepage}</url>\n'
        f'  <url type="bugtracker">{issues}</url>\n'
        f'  <url type="vcs-browser">{repo_url}</url>\n'
        "  <categories>\n"
        "    <category>System</category>\n"
        "    <category>TerminalEmulator</category>\n"
        "    <category>Development</category>\n"
        "    <category>Utility</category>\n"
        "  </categories>\n"
        "  <keywords>\n"
        "    <keyword>terminal</keyword>\n"
        "    <keyword>ssh</keyword>\n"
        "    <keyword>sftp</keyword>\n"
        "    <keyword>gpu</keyword>\n"
        "    <keyword>rust</keyword>\n"
        "  </keywords>\n"
        "  <provides>\n"
        "    <binary>pawsh</binary>\n"
        "  </provides>\n"
        '  <content_rating type="oars-1.1" />\n'
        "  <releases>\n"
        f'    <release version="{ver}" date="{rel_date}">\n'
        f'      <url type="details">{rel_url}</url>\n'
        "    </release>\n"
        "  </releases>\n"
        "</component>\n"
    )


def render_flatpak_desktop(_ctx: ManifestContext) -> str:
    return (
        "[Desktop Entry]\n"
        "Version=1.0\n"
        "Type=Application\n"
        "Name=Pawsh\n"
        "GenericName=Terminal Emulator & SSH Client\n"
        "GenericName[zh_CN]=终端模拟器与 SSH 客户端\n"
        "Comment=GPU-accelerated terminal emulator and pure-Rust SSH workstation\n"
        "Comment[zh_CN]=基于 Rust + GPUI 构建的 GPU 加速终端模拟器与纯 Rust SSH 工作台\n"
        "Exec=pawsh\n"
        f"Icon={FLATPAK_APP_ID}\n"
        "Terminal=false\n"
        "Categories=System;TerminalEmulator;Utility;Development;\n"
        "Keywords=shell;prompt;command;commandline;cmd;ssh;terminal;\n"
        "Keywords[zh_CN]=终端;命令行;控制台;ssh;shell;\n"
        "StartupNotify=true\n"
        "StartupWMClass=pawsh\n"
        "X-TerminalArgExec=-e\n"
        "X-TerminalArgTitle=-T\n"
        "X-TerminalArgDir=--working-directory=\n"
        "X-TerminalArgHold=--hold\n"
        "Actions=new-window;\n"
        "\n"
        "[Desktop Action new-window]\n"
        "Name=New Window\n"
        "Name[zh_CN]=新建窗口\n"
        "Exec=pawsh\n"
    )


def render_all_manifests(ctx: ManifestContext) -> dict[str, str]:
    """Render all 5 package manager manifest families into relative-path -> content."""
    rendered: dict[str, str] = {
        "homebrew/pawsh.rb": render_homebrew_cask(ctx),
        **render_winget_manifests(ctx),
        "scoop/pawsh.json": render_scoop_manifest(ctx),
        "aur/PKGBUILD": render_aur_pkgbuild(ctx),
        "aur/.SRCINFO": render_aur_srcinfo(ctx),
        f"flatpak/{FLATPAK_APP_ID}.yml": render_flatpak_manifest(ctx),
        f"flatpak/{FLATPAK_APP_ID}.metainfo.xml": render_flatpak_metainfo(ctx),
        "flatpak/pawsh.desktop": render_flatpak_desktop(ctx),
    }
    return dict(sorted(rendered.items()))


def write_manifests(out_dir: Path, rendered: dict[str, str]) -> list[Path]:
    written: list[Path] = []
    for rel_path, content in sorted(rendered.items()):
        dest = out_dir / rel_path
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_text(content, encoding="utf-8", newline="\n")
        written.append(dest)
    return written


def write_archive(archive_path: Path, rendered: dict[str, str], root_name: str) -> Path:
    archive_path.parent.mkdir(parents=True, exist_ok=True)
    with archive_path.open("wb") as raw_fh:
        # mtime=0 on both gzip header and tar entries makes the .tar.gz byte-for-byte deterministic.
        with gzip.GzipFile(
            filename="", mode="wb", compresslevel=9, fileobj=raw_fh, mtime=0
        ) as gz_fh:
            with tarfile.open(fileobj=gz_fh, mode="w") as tar:
                for rel_path, content in sorted(rendered.items()):
                    data = content.encode("utf-8")
                    info = tarfile.TarInfo(name=f"{root_name}/{rel_path}")
                    info.size = len(data)
                    info.mode = 0o644
                    info.mtime = 0
                    info.uid = 0
                    info.gid = 0
                    info.uname = ""
                    info.gname = ""
                    tar.addfile(info, io.BytesIO(data))
    return archive_path


def _parse_kv_sha256(entries: list[str]) -> dict[str, str]:
    parsed: dict[str, str] = {}
    for entry in entries:
        if "=" not in entry:
            raise ValueError(f"Expected KEY=SHA256 for --sha256, got: {entry!r}")
        key, val = entry.split("=", 1)
        parsed[key.strip()] = val.strip()
    return parsed


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--version",
        required=True,
        help="Release SemVer version without leading v (e.g. 0.5.0)",
    )
    parser.add_argument(
        "--tag",
        help="Git release tag (defaults to v<version>)",
    )
    parser.add_argument(
        "--repo",
        default=DEFAULT_REPO,
        help=f"GitHub owner/repo (default: {DEFAULT_REPO})",
    )
    parser.add_argument(
        "--homepage",
        default=DEFAULT_HOMEPAGE,
        help=f"Project homepage URL (default: {DEFAULT_HOMEPAGE})",
    )
    parser.add_argument(
        "--winget-id",
        default=DEFAULT_WINGET_ID,
        help=f"Winget PackageIdentifier (default: {DEFAULT_WINGET_ID})",
    )
    parser.add_argument(
        "--release-date",
        help="Release date in YYYY-MM-DD (defaults to current UTC date)",
    )
    parser.add_argument(
        "--checksums-file",
        help="Path to SHA256SUMS.txt produced by generate-release-manifest.py",
    )
    parser.add_argument(
        "--release-manifest",
        help="Path to release-manifest.json produced by generate-release-manifest.py",
    )
    parser.add_argument(
        "--sha256",
        action="append",
        default=[],
        metavar="KEY=HEX",
        help="Explicit checksum override by asset key or filename (repeatable)",
    )
    parser.add_argument("--sha256-macos-arm64", help="SHA-256 of macOS arm64 .dmg")
    parser.add_argument("--sha256-macos-x86_64", help="SHA-256 of macOS x86_64 .dmg")
    parser.add_argument(
        "--sha256-windows-x86_64-setup", help="SHA-256 of Windows x86_64 setup.exe"
    )
    parser.add_argument(
        "--sha256-windows-arm64-setup", help="SHA-256 of Windows arm64 setup.exe"
    )
    parser.add_argument(
        "--sha256-windows-x86_64-zip", help="SHA-256 of Windows x86_64 portable .zip"
    )
    parser.add_argument(
        "--sha256-windows-arm64-zip", help="SHA-256 of Windows arm64 portable .zip"
    )
    parser.add_argument(
        "--sha256-linux-x86_64-targz", help="SHA-256 of Linux x86_64 .tar.gz"
    )
    parser.add_argument(
        "--sha256-linux-arm64-targz", help="SHA-256 of Linux arm64 .tar.gz"
    )
    parser.add_argument(
        "--allow-placeholder-checksums",
        action="store_true",
        help="Allow all-zero 64-hex placeholder checksums (for checked-in templates only)",
    )
    parser.add_argument(
        "--out-dir",
        default="packaging",
        help="Destination directory for generated manifests (default: packaging)",
    )
    parser.add_argument(
        "--archive-out",
        help="Optional path to also write a deterministic .tar.gz bundle of all manifests",
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)

    version = args.version.strip()
    if version.startswith(("v", "V")):
        version = version[1:]
    if not SEMVER_RE.match(version):
        print(f"Error: invalid SemVer version: {args.version!r}", file=sys.stderr)
        return 1

    tag = (args.tag or f"v{version}").strip()
    repo = args.repo.strip()
    if not REPO_RE.match(repo):
        print(f"Error: invalid GitHub owner/repo: {repo!r}", file=sys.stderr)
        return 1

    winget_id = args.winget_id.strip()
    if not WINGET_ID_RE.match(winget_id):
        print(f"Error: invalid Winget PackageIdentifier: {winget_id!r}", file=sys.stderr)
        return 1

    release_date = (
        args.release_date.strip()
        if args.release_date
        else datetime.now(timezone.utc).strftime("%Y-%m-%d")
    )
    if not DATE_RE.match(release_date):
        print(
            f"Error: --release-date must match YYYY-MM-DD, got: {release_date!r}",
            file=sys.stderr,
        )
        return 1

    file_checksums: dict[str, str] = {}
    try:
        if args.release_manifest:
            manifest_path = Path(args.release_manifest)
            if not manifest_path.is_file():
                raise ValueError(f"Release manifest not found: {manifest_path}")
            file_checksums.update(
                parse_release_manifest_json(manifest_path.read_text(encoding="utf-8"))
            )
        if args.checksums_file:
            sums_path = Path(args.checksums_file)
            if not sums_path.is_file():
                raise ValueError(f"Checksums file not found: {sums_path}")
            file_checksums.update(
                parse_checksums_file(sums_path.read_text(encoding="utf-8"))
            )

        overrides = _parse_kv_sha256(args.sha256)
        flag_map = {
            "macos_arm64_dmg": args.sha256_macos_arm64,
            "macos_x86_64_dmg": args.sha256_macos_x86_64,
            "windows_x86_64_setup": args.sha256_windows_x86_64_setup,
            "windows_arm64_setup": args.sha256_windows_arm64_setup,
            "windows_x86_64_zip": args.sha256_windows_x86_64_zip,
            "windows_arm64_zip": args.sha256_windows_arm64_zip,
            "linux_x86_64_targz": args.sha256_linux_x86_64_targz,
            "linux_arm64_targz": args.sha256_linux_arm64_targz,
        }
        for key, val in flag_map.items():
            if val:
                overrides[key] = val

        checksums = resolve_asset_checksums(
            version,
            file_checksums=file_checksums,
            overrides=overrides,
            allow_placeholders=args.allow_placeholder_checksums,
        )
    except ValueError as exc:
        print(f"Error: {exc}", file=sys.stderr)
        return 1

    ctx = ManifestContext(
        version=version,
        tag=tag,
        repo=repo,
        release_date=release_date,
        checksums=checksums,
        winget_id=winget_id,
        homepage=args.homepage.strip(),
        is_template=args.allow_placeholder_checksums,
    )
    rendered = render_all_manifests(ctx)
    out_dir = Path(args.out_dir)
    written = write_manifests(out_dir, rendered)

    if args.archive_out:
        archive_path = write_archive(
            Path(args.archive_out),
            rendered,
            root_name=f"Pawsh-{version}-package-manifests",
        )
        print(f"Wrote {len(written)} manifests to {out_dir} and archive {archive_path}")
    else:
        print(f"Wrote {len(written)} manifests to {out_dir}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
