#!/usr/bin/env python3
"""Automated unit tests for Pawsh OS shell integrations and package manager manifests.

Pure Python standard library only (zero third-party dependencies).
Run via:
    python scripts/test_package_manifests.py
"""

from __future__ import annotations

import ast
import contextlib
import importlib.util
import io
import json
import os
import plistlib
import re
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import types
import unittest
from unittest import mock
import xml.etree.ElementTree as ET
from pathlib import Path
from typing import Any

# Avoid leaving untracked __pycache__ directories inside packaging/ and scripts/.
sys.dont_write_bytecode = True

REPO_ROOT = Path(__file__).resolve().parent.parent
GENERATOR_SCRIPT = REPO_ROOT / "scripts" / "generate-package-manifests.py"
CI_WORKFLOW = REPO_ROOT / ".github" / "workflows" / "ci.yml"
RELEASE_WORKFLOW = REPO_ROOT / ".github" / "workflows" / "release.yml"
PAWSH_ISS = REPO_ROOT / "packaging" / "windows" / "pawsh.iss"
ZH_CN_ISL = REPO_ROOT / "packaging" / "windows" / "ChineseSimplified.isl"


def _load_generator_module():
    spec = importlib.util.spec_from_file_location(
        "generate_package_manifests", GENERATOR_SCRIPT
    )
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    sys.modules["generate_package_manifests"] = mod
    spec.loader.exec_module(mod)
    return mod


gen_mod = _load_generator_module()


# ---------------------------------------------------------------------------
# Pure-Python YAML parser & structural validator (zero external dependencies)
# ---------------------------------------------------------------------------


def _parse_yaml_scalar(raw: str) -> Any:
    val = raw.strip()
    if val == "":
        return ""
    if val in ("null", "~"):
        return None
    if val == "true":
        return True
    if val == "false":
        return False
    if val.startswith("'") and val.endswith("'") and len(val) >= 2:
        inner = val[1:-1]
        # Single-quoted YAML escapes literal ' as ''.
        if "'" in inner.replace("''", ""):
            raise ValueError(f"Unescaped single quote in scalar: {raw!r}")
        return inner.replace("''", "'")
    if val.startswith('"') and val.endswith('"') and len(val) >= 2:
        return json.loads(val)
    if val.startswith("[") and val.endswith("]"):
        inner = val[1:-1].strip()
        if not inner:
            return []
        return [_parse_yaml_scalar(item) for item in inner.split(",")]
    if val.startswith("{") and val.endswith("}"):
        inner = val[1:-1].strip()
        if not inner:
            return {}
        out: dict[str, Any] = {}
        for part in inner.split(","):
            if ":" not in part:
                raise ValueError(f"Invalid flow mapping entry: {part!r}")
            k, v = part.split(":", 1)
            out[k.strip()] = _parse_yaml_scalar(v)
        return out
    if re.fullmatch(r"-?[0-9]+", val):
        return int(val)
    # Reject unbalanced leading quotes in unquoted scalars.
    if val[0] in ("'", '"'):
        raise ValueError(f"Unclosed quote in YAML scalar: {raw!r}")
    return val


def _strip_yaml_comment(line: str) -> str:
    in_single = False
    in_double = False
    escaped = False
    for idx, ch in enumerate(line):
        if escaped:
            escaped = False
            continue
        if in_double and ch == "\\":
            escaped = True
            continue
        if ch == "'" and not in_double:
            in_single = not in_single
        elif ch == '"' and not in_single:
            in_double = not in_double
        elif ch == "#" and not in_single and not in_double:
            if idx == 0 or line[idx - 1].isspace():
                return line[:idx].rstrip()
    if in_single or in_double:
        raise ValueError(f"Unclosed string literal on YAML line: {line!r}")
    return line.rstrip()


def _split_yaml_key_val(content: str) -> tuple[str, str] | None:
    in_single = False
    in_double = False
    escaped = False
    for idx, ch in enumerate(content):
        if escaped:
            escaped = False
            continue
        if in_double and ch == "\\":
            escaped = True
            continue
        if ch == "'" and not in_double:
            in_single = not in_single
        elif ch == '"' and not in_single:
            in_double = not in_double
        elif ch == ":" and not in_single and not in_double:
            if idx + 1 == len(content) or content[idx + 1] == " ":
                key = content[:idx].strip()
                val = content[idx + 1 :].strip()
                if key.startswith(("'", '"')) and key.endswith(key[0]):
                    key = str(_parse_yaml_scalar(key))
                return key, val
    return None


def parse_yaml_strict(text: str, source_name: str = "<yaml>") -> Any:
    """Validate and parse block-style YAML using Python stdlib (plus PyYAML if installed)."""
    # Optional cross-check with PyYAML whenever available in CI/local environments.
    if importlib.util.find_spec("yaml") is not None:
        import yaml  # type: ignore[import-not-found]

        return yaml.safe_load(text)

    raw_lines = text.splitlines()
    tokens: list[tuple[int, int, str]] = []
    idx = 0
    while idx < len(raw_lines):
        raw = raw_lines[idx]
        line_no = idx + 1
        stripped_leading = raw.lstrip(" ")
        if "\t" in raw[: len(raw) - len(stripped_leading)]:
            raise ValueError(f"{source_name}:{line_no}: tabs are forbidden in YAML indentation")
        if not stripped_leading or stripped_leading.startswith("#"):
            idx += 1
            continue
        indent = len(raw) - len(stripped_leading)
        cleaned = _strip_yaml_comment(stripped_leading)
        if not cleaned:
            idx += 1
            continue
        tokens.append((line_no, indent, cleaned))
        idx += 1

    # Also validate block scalars directly from raw_lines by running a dedicated block parser.
    pos = 0

    def skip_blank_and_comments(i: int) -> int:
        while i < len(raw_lines):
            r = raw_lines[i]
            s = r.lstrip(" ")
            if "\t" in r[: len(r) - len(s)]:
                raise ValueError(f"{source_name}:{i + 1}: tab in YAML indentation")
            if not s or s.startswith("#"):
                i += 1
                continue
            return i
        return i

    def read_block_scalar(start_idx: int, parent_indent: int, style: str) -> tuple[str, int]:
        collected: list[str] = []
        block_indent: int | None = None
        i = start_idx
        while i < len(raw_lines):
            r = raw_lines[i]
            if not r.strip():
                collected.append("")
                i += 1
                continue
            cur_indent = len(r) - len(r.lstrip(" "))
            if cur_indent <= parent_indent:
                break
            if block_indent is None:
                block_indent = cur_indent
            if cur_indent < block_indent:
                raise ValueError(
                    f"{source_name}:{i + 1}: inconsistent block scalar indentation"
                )
            collected.append(r[block_indent:])
            i += 1
        while collected and collected[-1] == "":
            collected.pop()
        if style.startswith(">"):
            joined = " ".join(part.strip() for part in collected if part.strip())
        else:
            joined = "\n".join(collected)
        return joined, i

    def parse_node(i: int, min_indent: int) -> tuple[Any, int]:
        i = skip_blank_and_comments(i)
        if i >= len(raw_lines):
            return None, i
        r = raw_lines[i]
        indent = len(r) - len(r.lstrip(" "))
        if indent < min_indent:
            return None, i
        s = _strip_yaml_comment(r[indent:])
        if s == "-" or s.startswith("- "):
            return parse_seq(i, indent)
        return parse_map(i, indent)

    def parse_seq(i: int, seq_indent: int) -> tuple[list[Any], int]:
        items: list[Any] = []
        while True:
            i = skip_blank_and_comments(i)
            if i >= len(raw_lines):
                break
            r = raw_lines[i]
            indent = len(r) - len(r.lstrip(" "))
            if indent < seq_indent:
                break
            if indent > seq_indent:
                raise ValueError(
                    f"{source_name}:{i + 1}: unexpected indentation {indent} in sequence (expected {seq_indent})"
                )
            s = _strip_yaml_comment(r[indent:])
            if not (s == "-" or s.startswith("- ")):
                break
            rest = s[2:].strip() if s.startswith("- ") else ""
            if not rest:
                val, i = parse_node(i + 1, seq_indent + 1)
                items.append(val)
                continue
            kv = _split_yaml_key_val(rest)
            if kv is not None:
                key, val_raw = kv
                entry: dict[str, Any] = {}
                item_indent = seq_indent + 2
                if val_raw in ("|", "|-", "|+", ">", ">-", ">+"):
                    entry[key], i = read_block_scalar(i + 1, seq_indent, val_raw)
                elif val_raw == "":
                    entry[key], i = parse_node(i + 1, item_indent + 1)
                else:
                    entry[key] = _parse_yaml_scalar(val_raw)
                    i += 1
                # Read remaining keys belonging to this inline sequence-item mapping.
                next_i = skip_blank_and_comments(i)
                if next_i < len(raw_lines):
                    next_indent = len(raw_lines[next_i]) - len(
                        raw_lines[next_i].lstrip(" ")
                    )
                    if next_indent == item_indent and not raw_lines[next_i][
                        next_indent:
                    ].startswith("- "):
                        extra, i = parse_map(next_i, item_indent)
                        for k, v in extra.items():
                            if k in entry:
                                raise ValueError(
                                    f"{source_name}:{next_i + 1}: duplicate key {k!r}"
                                )
                            entry[k] = v
                items.append(entry)
            elif rest in ("|", "|-", "|+", ">", ">-", ">+"):
                val, i = read_block_scalar(i + 1, seq_indent, rest)
                items.append(val)
            else:
                items.append(_parse_yaml_scalar(rest))
                i += 1
        return items, i

    def parse_map(i: int, map_indent: int) -> tuple[dict[str, Any], int]:
        mapping: dict[str, Any] = {}
        while True:
            i = skip_blank_and_comments(i)
            if i >= len(raw_lines):
                break
            r = raw_lines[i]
            indent = len(r) - len(r.lstrip(" "))
            if indent < map_indent:
                break
            if indent > map_indent:
                raise ValueError(
                    f"{source_name}:{i + 1}: unexpected indentation {indent} in mapping (expected {map_indent})"
                )
            s = _strip_yaml_comment(r[indent:])
            kv = _split_yaml_key_val(s)
            if kv is None:
                raise ValueError(
                    f"{source_name}:{i + 1}: expected 'key: value' mapping entry, got {s!r}"
                )
            key, val_raw = kv
            if key in mapping:
                raise ValueError(f"{source_name}:{i + 1}: duplicate YAML key {key!r}")
            if val_raw in ("|", "|-", "|+", ">", ">-", ">+"):
                mapping[key], i = read_block_scalar(i + 1, map_indent, val_raw)
            elif val_raw == "":
                next_i = skip_blank_and_comments(i + 1)
                if next_i >= len(raw_lines):
                    mapping[key] = None
                    i = next_i
                else:
                    next_indent = len(raw_lines[next_i]) - len(
                        raw_lines[next_i].lstrip(" ")
                    )
                    next_s = _strip_yaml_comment(raw_lines[next_i][next_indent:])
                    if next_indent == map_indent and (
                        next_s == "-" or next_s.startswith("- ")
                    ):
                        mapping[key], i = parse_seq(next_i, next_indent)
                    elif next_indent > map_indent:
                        mapping[key], i = parse_node(next_i, next_indent)
                    else:
                        mapping[key] = None
                        i = next_i
            else:
                mapping[key] = _parse_yaml_scalar(val_raw)
                i += 1
        return mapping, i

    result, end_i = parse_node(pos, 0)
    end_i = skip_blank_and_comments(end_i)
    if end_i < len(raw_lines):
        raise ValueError(
            f"{source_name}:{end_i + 1}: unexpected trailing YAML content: {raw_lines[end_i]!r}"
        )
    return result


# ---------------------------------------------------------------------------
# Helpers for mock checksums and Inno Setup / Ruby / PKGBUILD checks
# ---------------------------------------------------------------------------


def _mock_sha256_map(version: str) -> dict[str, str]:
    digests = {
        f"Pawsh-{version}-macos-arm64.dmg": "a1" * 32,
        f"Pawsh-{version}-macos-x86_64.dmg": "b2" * 32,
        f"Pawsh-{version}-windows-x86_64-setup.exe": "c3" * 32,
        f"Pawsh-{version}-windows-arm64-setup.exe": "d4" * 32,
        f"Pawsh-{version}-windows-x86_64.zip": "e5" * 32,
        f"Pawsh-{version}-windows-arm64.zip": "f6" * 32,
        f"Pawsh-{version}-linux-x86_64.tar.gz": "1a" * 32,
        f"Pawsh-{version}-linux-arm64.tar.gz": "2b" * 32,
    }
    return digests


def _unescape_inno_quoted(raw_value: str) -> str:
    raw = raw_value.strip()
    if not (raw.startswith('"') and raw.endswith('"') and len(raw) >= 2):
        raise AssertionError(f"Expected Inno quoted string, got: {raw!r}")
    return raw[1:-1].replace('""', '"')


def _parse_inno_registry_entries(iss_text: str) -> list[dict[str, str]]:
    in_registry = False
    entries: list[dict[str, str]] = []
    for raw_line in iss_text.splitlines():
        line = raw_line.strip()
        if not line or line.startswith(";"):
            continue
        if line.startswith("[") and line.endswith("]"):
            in_registry = line.lower() == "[registry]"
            continue
        if not in_registry:
            continue
        fields: dict[str, str] = {}
        # Split Inno parameters on ';' outside double-quoted strings.
        parts: list[str] = []
        buf: list[str] = []
        in_quote = False
        i = 0
        while i < len(line):
            ch = line[i]
            if ch == '"':
                if in_quote and i + 1 < len(line) and line[i + 1] == '"':
                    buf.append('""')
                    i += 2
                    continue
                in_quote = not in_quote
                buf.append(ch)
            elif ch == ";" and not in_quote:
                parts.append("".join(buf).strip())
                buf = []
            else:
                buf.append(ch)
            i += 1
        if in_quote:
            raise AssertionError(f"Unbalanced quotes in [Registry] line: {line!r}")
        if buf:
            parts.append("".join(buf).strip())
        for part in parts:
            if not part:
                continue
            key, sep, val = part.partition(":")
            if not sep:
                raise AssertionError(f"Malformed [Registry] parameter: {part!r}")
            fields[key.strip()] = val.strip()
        entries.append(fields)
    return entries


# ---------------------------------------------------------------------------
# Test Suites
# ---------------------------------------------------------------------------


class PackageManifestGenerationTests(unittest.TestCase):
    def test_cli_generates_all_five_package_managers_deterministically(self) -> None:
        version = "0.6.0"
        repo = "laolarou726/Pawsh"
        release_date = "2026-12-25"
        mock_sums = _mock_sha256_map(version)

        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            sums_file = tmp_path / "SHA256SUMS.txt"
            sums_file.write_text(
                "\n".join(f"{sha}  {name}" for name, sha in sorted(mock_sums.items()))
                + "\n",
                encoding="utf-8",
            )

            out_a = tmp_path / "out-a"
            out_b = tmp_path / "out-b"
            arc_a = tmp_path / "manifests-a.tar.gz"
            arc_b = tmp_path / "manifests-b.tar.gz"

            for out_dir, arc in ((out_a, arc_a), (out_b, arc_b)):
                proc = subprocess.run(
                    [
                        sys.executable,
                        str(GENERATOR_SCRIPT),
                        "--version",
                        version,
                        "--repo",
                        repo,
                        "--release-date",
                        release_date,
                        "--checksums-file",
                        str(sums_file),
                        "--out-dir",
                        str(out_dir),
                        "--archive-out",
                        str(arc),
                    ],
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertEqual(proc.returncode, 0, proc.stderr)

            expected_files = [
                "aur/.SRCINFO",
                "aur/PKGBUILD",
                "flatpak/io.github.pawsh.Pawsh.metainfo.xml",
                "flatpak/io.github.pawsh.Pawsh.yml",
                "flatpak/pawsh.desktop",
                "homebrew/pawsh.rb",
                "scoop/pawsh.json",
                "winget/Pawsh.Pawsh.installer.yaml",
                "winget/Pawsh.Pawsh.locale.en-US.yaml",
                "winget/Pawsh.Pawsh.locale.zh-CN.yaml",
                "winget/Pawsh.Pawsh.yaml",
            ]
            actual_files = sorted(
                p.relative_to(out_a).as_posix() for p in out_a.rglob("*") if p.is_file()
            )
            self.assertEqual(actual_files, expected_files)

            # Byte-for-byte determinism across runs (files + .tar.gz archive).
            for rel in expected_files:
                self.assertEqual(
                    (out_a / rel).read_bytes(),
                    (out_b / rel).read_bytes(),
                    f"Non-deterministic output for {rel}",
                )
            self.assertEqual(arc_a.read_bytes(), arc_b.read_bytes())

            with tarfile.open(arc_a, "r:gz") as tar:
                members = sorted(tar.getnames())
                self.assertEqual(
                    members,
                    [f"Pawsh-{version}-package-manifests/{rel}" for rel in expected_files],
                )

            # 1. Validate Homebrew Cask (Ruby structure + required fields)
            cask = (out_a / "homebrew/pawsh.rb").read_text(encoding="utf-8")
            self._assert_valid_homebrew_cask(
                cask,
                version=version,
                repo=repo,
                arm_sha="a1" * 32,
                intel_sha="b2" * 32,
            )

            # 2. Validate Winget multi-file schema 1.28.0 YAML
            self._assert_valid_winget_dir(
                out_a / "winget",
                pkg_id="Pawsh.Pawsh",
                version=version,
                repo=repo,
                release_date=release_date,
                x64_sha=("c3" * 32).upper(),
                arm64_sha=("d4" * 32).upper(),
            )

            # 3. Validate Scoop JSON manifest
            scoop_raw = (out_a / "scoop/pawsh.json").read_text(encoding="utf-8")
            scoop = json.loads(scoop_raw)
            self.assertEqual(scoop["version"], version)
            self.assertEqual(
                scoop["architecture"]["64bit"]["url"],
                f"https://github.com/{repo}/releases/download/v{version}/Pawsh-{version}-windows-x86_64.zip",
            )
            self.assertEqual(scoop["architecture"]["64bit"]["hash"], "e5" * 32)
            self.assertEqual(scoop["architecture"]["arm64"]["hash"], "f6" * 32)
            self.assertEqual(scoop["bin"], "pawsh.exe")
            self.assertEqual(scoop["shortcuts"], [["pawsh.exe", "Pawsh"]])
            self.assertEqual(scoop["checkver"]["github"], f"https://github.com/{repo}")
            self.assertIn("$version", scoop["autoupdate"]["architecture"]["64bit"]["url"])
            self.assertEqual(scoop["autoupdate"]["hash"]["url"], "$baseurl/SHA256SUMS.txt")

            # 4. Validate AUR PKGBUILD & .SRCINFO
            pkgbuild = (out_a / "aur/PKGBUILD").read_text(encoding="utf-8")
            srcinfo = (out_a / "aur/.SRCINFO").read_text(encoding="utf-8")
            self._assert_valid_aur(
                pkgbuild,
                srcinfo,
                version=version,
                x86_sha="1a" * 32,
                arm_sha="2b" * 32,
            )

            # 5. Validate Flatpak YAML + AppStream XML + desktop file
            fp_yml = parse_yaml_strict(
                (out_a / "flatpak/io.github.pawsh.Pawsh.yml").read_text(encoding="utf-8"),
                "flatpak/io.github.pawsh.Pawsh.yml",
            )
            self.assertEqual(fp_yml["id"], "io.github.pawsh.Pawsh")
            self.assertEqual(fp_yml["command"], "pawsh")
            self.assertIn("--socket=wayland", fp_yml["finish-args"])
            self.assertIn("--socket=fallback-x11", fp_yml["finish-args"])
            self.assertNotIn("--filesystem=home", fp_yml["finish-args"])
            self.assertNotIn("--talk-name=org.freedesktop.Flatpak", fp_yml["finish-args"])
            self.assertIn("--talk-name=org.freedesktop.portal.Desktop", fp_yml["finish-args"])
            self.assertIn("--filesystem=xdg-config/pawsh:create", fp_yml["finish-args"])
            self.assertIn("--filesystem=xdg-data/pawsh:create", fp_yml["finish-args"])
            self.assertIn("--filesystem=xdg-cache/pawsh:create", fp_yml["finish-args"])
            self.assertIn("--filesystem=~/.ssh:ro", fp_yml["finish-args"])
            self.assertIn("--device=dri", fp_yml["finish-args"])
            mod0 = fp_yml["modules"][0]
            self.assertEqual(mod0["name"], "pawsh")
            sources = mod0["sources"]
            x86_src = next(s for s in sources if s.get("only-arches") == ["x86_64"])
            arm_src = next(s for s in sources if s.get("only-arches") == ["aarch64"])
            self.assertEqual(x86_src["sha256"], "1a" * 32)
            self.assertEqual(arm_src["sha256"], "2b" * 32)

            fp_xml = ET.fromstring(
                (out_a / "flatpak/io.github.pawsh.Pawsh.metainfo.xml").read_text(
                    encoding="utf-8"
                )
            )
            self.assertEqual(fp_xml.tag, "component")
            self.assertEqual(fp_xml.findtext("id"), "io.github.pawsh.Pawsh")
            self.assertEqual(fp_xml.findtext("project_license"), "MIT")
            self.assertEqual(
                fp_xml.findtext("launchable"), "io.github.pawsh.Pawsh.desktop"
            )
            release_el = fp_xml.find("./releases/release")
            assert release_el is not None
            self.assertEqual(release_el.attrib["version"], version)
            self.assertEqual(release_el.attrib["date"], release_date)

            fp_desktop = (out_a / "flatpak/pawsh.desktop").read_text(encoding="utf-8")
            self.assertIn("[Desktop Entry]", fp_desktop)
            self.assertIn("Icon=io.github.pawsh.Pawsh", fp_desktop)
            self.assertIn("Exec=pawsh", fp_desktop)

    def test_release_manifest_json_and_prerelease_aur_pkgver(self) -> None:
        version = "0.6.0-beta.1"
        mock_sums = _mock_sha256_map(version)
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            manifest_json = tmp_path / "release-manifest.json"
            manifest_json.write_text(
                json.dumps(
                    {
                        "schemaVersion": 1,
                        "version": version,
                        "assets": [
                            {"filename": name, "sha256": sha}
                            for name, sha in mock_sums.items()
                        ],
                    }
                ),
                encoding="utf-8",
            )
            out_dir = tmp_path / "out"
            with contextlib.redirect_stdout(io.StringIO()):
                rc = gen_mod.main(
                    [
                        "--version",
                        version,
                        "--release-date",
                        "2026-12-26",
                        "--release-manifest",
                        str(manifest_json),
                        "--out-dir",
                        str(out_dir),
                    ]
                )
            self.assertEqual(rc, 0)
            pkgbuild = (out_dir / "aur/PKGBUILD").read_text(encoding="utf-8")
            srcinfo = (out_dir / "aur/.SRCINFO").read_text(encoding="utf-8")
            self.assertIn("pkgver=0.6.0_beta.1\n", pkgbuild)
            self.assertIn("_upstream_ver=0.6.0-beta.1\n", pkgbuild)
            self.assertIn("\tpkgver = 0.6.0_beta.1\n", srcinfo)
            self.assertIn("Pawsh-0.6.0-beta.1-linux-x86_64.tar.gz", srcinfo)

    def test_all_digit_sha256_is_quoted_as_yaml_string(self) -> None:
        all_digit = "3" * 64
        sci_like = "1" * 60 + "e123"
        with tempfile.TemporaryDirectory() as tmp:
            out_dir = Path(tmp) / "out"
            with contextlib.redirect_stdout(io.StringIO()):
                rc = gen_mod.main(
                    [
                        "--version",
                        "0.6.1",
                        "--release-date",
                        "2026-12-27",
                        "--sha256-macos-arm64",
                        all_digit,
                        "--sha256-macos-x86_64",
                        all_digit,
                        "--sha256-windows-x86_64-setup",
                        all_digit,
                        "--sha256-windows-arm64-setup",
                        sci_like,
                        "--sha256-windows-x86_64-zip",
                        all_digit,
                        "--sha256-windows-arm64-zip",
                        all_digit,
                        "--sha256-linux-x86_64-targz",
                        all_digit,
                        "--sha256-linux-arm64-targz",
                        sci_like,
                        "--out-dir",
                        str(out_dir),
                    ]
                )
            self.assertEqual(rc, 0)
            inst_doc = parse_yaml_strict(
                (out_dir / "winget/Pawsh.Pawsh.installer.yaml").read_text(encoding="utf-8"),
                "installer.yaml",
            )
            by_arch = {e["Architecture"]: e for e in inst_doc["Installers"]}
            self.assertIsInstance(by_arch["x64"]["InstallerSha256"], str)
            self.assertEqual(by_arch["x64"]["InstallerSha256"], all_digit)
            self.assertIsInstance(by_arch["arm64"]["InstallerSha256"], str)
            self.assertEqual(by_arch["arm64"]["InstallerSha256"], sci_like.upper())

            fp_doc = parse_yaml_strict(
                (out_dir / "flatpak/io.github.pawsh.Pawsh.yml").read_text(encoding="utf-8"),
                "flatpak.yml",
            )
            sources = fp_doc["modules"][0]["sources"]
            x86_src = next(s for s in sources if s.get("only-arches") == ["x86_64"])
            arm_src = next(s for s in sources if s.get("only-arches") == ["aarch64"])
            self.assertIsInstance(x86_src["sha256"], str)
            self.assertEqual(x86_src["sha256"], all_digit)
            self.assertIsInstance(arm_src["sha256"], str)
            self.assertEqual(arm_src["sha256"], sci_like)

    def test_rejects_missing_or_placeholder_checksums_in_release_mode(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out_dir = Path(tmp) / "out"
            # Missing checksums must fail cleanly.
            stderr_buf = io.StringIO()
            with contextlib.redirect_stderr(stderr_buf):
                rc_missing = gen_mod.main(
                    ["--version", "0.6.0", "--release-date", "2026-12-25", "--out-dir", str(out_dir)]
                )
            self.assertNotEqual(rc_missing, 0)
            self.assertIn("Missing SHA-256", stderr_buf.getvalue())

            # All-zero placeholder checksums must be rejected unless --allow-placeholder-checksums is set.
            sums_file = Path(tmp) / "SHA256SUMS.txt"
            sums_file.write_text(
                "\n".join(
                    f"{'0' * 64}  {name}" for name in _mock_sha256_map("0.6.0")
                )
                + "\n",
                encoding="utf-8",
            )
            stderr_buf = io.StringIO()
            with contextlib.redirect_stderr(stderr_buf):
                rc_zero = gen_mod.main(
                    [
                        "--version",
                        "0.6.0",
                        "--release-date",
                        "2026-12-25",
                        "--checksums-file",
                        str(sums_file),
                        "--out-dir",
                        str(out_dir),
                    ]
                )
            self.assertNotEqual(rc_zero, 0)
            self.assertIn("Placeholder all-zero SHA-256", stderr_buf.getvalue())

    def test_checked_in_templates_are_valid_and_match_cargo_version(self) -> None:
        cargo = tomllib.loads((REPO_ROOT / "Cargo.toml").read_text(encoding="utf-8"))
        cargo_ver = cargo["workspace"]["package"]["version"]
        zero_sha = "0" * 64
        changelog_text = (REPO_ROOT / "CHANGELOG.md").read_text(encoding="utf-8")
        date_match = re.search(
            rf"^##\s+\[?{re.escape(cargo_ver)}\]?\s*[-–—]\s*(\d{{4}}-\d{{2}}-\d{{2}})\s*$",
            changelog_text,
            re.MULTILINE,
        )
        self.assertIsNotNone(date_match, f"CHANGELOG.md missing date for {cargo_ver}")
        assert date_match is not None
        expected_release_date = date_match.group(1)

        self._assert_valid_homebrew_cask(
            (REPO_ROOT / "packaging/homebrew/pawsh.rb").read_text(encoding="utf-8"),
            version=cargo_ver,
            repo="laolarou726/Pawsh",
            arm_sha=zero_sha,
            intel_sha=zero_sha,
        )
        self._assert_valid_winget_dir(
            REPO_ROOT / "packaging/winget",
            pkg_id="Pawsh.Pawsh",
            version=cargo_ver,
            repo="laolarou726/Pawsh",
            release_date=expected_release_date,
            x64_sha=zero_sha,
            arm64_sha=zero_sha,
        )
        scoop = json.loads(
            (REPO_ROOT / "packaging/scoop/pawsh.json").read_text(encoding="utf-8")
        )
        self.assertEqual(scoop["version"], cargo_ver)
        self.assertEqual(scoop["bin"], "pawsh.exe")

        self._assert_valid_aur(
            (REPO_ROOT / "packaging/aur/PKGBUILD").read_text(encoding="utf-8"),
            (REPO_ROOT / "packaging/aur/.SRCINFO").read_text(encoding="utf-8"),
            version=cargo_ver,
            x86_sha=zero_sha,
            arm_sha=zero_sha,
        )

        fp_yml = parse_yaml_strict(
            (REPO_ROOT / "packaging/flatpak/io.github.pawsh.Pawsh.yml").read_text(
                encoding="utf-8"
            ),
            "packaging/flatpak/io.github.pawsh.Pawsh.yml",
        )
        self.assertEqual(fp_yml["id"], "io.github.pawsh.Pawsh")
        self.assertNotIn("--filesystem=home", fp_yml["finish-args"])
        self.assertNotIn("--talk-name=org.freedesktop.Flatpak", fp_yml["finish-args"])
        self.assertIn("--talk-name=org.freedesktop.portal.Desktop", fp_yml["finish-args"])
        self.assertIn("--filesystem=xdg-config/pawsh:create", fp_yml["finish-args"])
        self.assertIn("--filesystem=xdg-data/pawsh:create", fp_yml["finish-args"])
        self.assertIn("--filesystem=xdg-cache/pawsh:create", fp_yml["finish-args"])
        self.assertIn("--filesystem=~/.ssh:ro", fp_yml["finish-args"])
        fp_xml = ET.fromstring(
            (
                REPO_ROOT / "packaging/flatpak/io.github.pawsh.Pawsh.metainfo.xml"
            ).read_text(encoding="utf-8")
        )
        self.assertEqual(fp_xml.findtext("id"), "io.github.pawsh.Pawsh")

    def _assert_valid_homebrew_cask(
        self,
        text: str,
        *,
        version: str,
        repo: str,
        arm_sha: str,
        intel_sha: str,
    ) -> None:
        self.assertIn('cask "pawsh" do', text)
        self.assertIn('arch arm: "arm64", intel: "x86_64"', text)
        self.assertIn(f'version "{version}"', text)
        self.assertIn(f'arm:   "{arm_sha}"', text)
        self.assertIn(f'intel: "{intel_sha}"', text)
        self.assertIn(f'verified: "github.com/{repo}/"', text)
        self.assertIn('app "Pawsh.app"', text)
        self.assertIn('binary "#{appdir}/Pawsh.app/Contents/MacOS/pawsh"', text)
        self.assertIn("zap trash: [", text)
        self.assertIn("caveats <<~EOS", text)
        self.assertIn("com.apple.quarantine", text)
        self.assertLess(text.index("zap trash: ["), text.index("caveats <<~EOS"))
        # Balanced Ruby `do` ... `end` blocks and brackets.
        do_count = len(re.findall(r"\bdo\b", text))
        end_count = len(re.findall(r"^\s*end\s*$", text, re.MULTILINE))
        self.assertEqual(do_count, end_count)
        self.assertEqual(text.count("["), text.count("]"))

    def _assert_valid_winget_dir(
        self,
        winget_dir: Path,
        *,
        pkg_id: str,
        version: str,
        repo: str,
        release_date: str,
        x64_sha: str,
        arm64_sha: str,
    ) -> None:
        ver_doc = parse_yaml_strict(
            (winget_dir / f"{pkg_id}.yaml").read_text(encoding="utf-8"),
            f"{pkg_id}.yaml",
        )
        inst_doc = parse_yaml_strict(
            (winget_dir / f"{pkg_id}.installer.yaml").read_text(encoding="utf-8"),
            f"{pkg_id}.installer.yaml",
        )
        en_doc = parse_yaml_strict(
            (winget_dir / f"{pkg_id}.locale.en-US.yaml").read_text(encoding="utf-8"),
            f"{pkg_id}.locale.en-US.yaml",
        )
        zh_doc = parse_yaml_strict(
            (winget_dir / f"{pkg_id}.locale.zh-CN.yaml").read_text(encoding="utf-8"),
            f"{pkg_id}.locale.zh-CN.yaml",
        )

        for doc, mtype in (
            (ver_doc, "version"),
            (inst_doc, "installer"),
            (en_doc, "defaultLocale"),
            (zh_doc, "locale"),
        ):
            self.assertEqual(doc["PackageIdentifier"], pkg_id)
            self.assertEqual(doc["PackageVersion"], version)
            self.assertEqual(doc["ManifestType"], mtype)
            self.assertEqual(doc["ManifestVersion"], "1.28.0")

        for filename, schema_kind in (
            (f"{pkg_id}.yaml", "version"),
            (f"{pkg_id}.installer.yaml", "installer"),
            (f"{pkg_id}.locale.en-US.yaml", "defaultLocale"),
            (f"{pkg_id}.locale.zh-CN.yaml", "locale"),
        ):
            raw_yaml = (winget_dir / filename).read_text(encoding="utf-8")
            self.assertIn(
                f"winget-manifest.{schema_kind}.1.28.0.schema.json",
                raw_yaml,
            )

        self.assertEqual(ver_doc["DefaultLocale"], "en-US")
        self.assertEqual(inst_doc["InstallerType"], "inno")
        self.assertEqual(str(inst_doc["ReleaseDate"]), release_date)
        installers = {entry["Architecture"]: entry for entry in inst_doc["Installers"]}
        self.assertEqual(set(installers.keys()), {"x64", "arm64"})
        self.assertEqual(
            installers["x64"]["InstallerUrl"],
            f"https://github.com/{repo}/releases/download/v{version}/Pawsh-{version}-windows-x86_64-setup.exe",
        )
        self.assertEqual(installers["x64"]["InstallerSha256"], x64_sha)
        self.assertEqual(
            installers["x64"]["ProductCode"],
            "{B3C7F8E2-4D91-4A6F-8E3B-9F2C6D1A5B7E}_is1",
        )
        self.assertEqual(
            installers["x64"]["AppsAndFeaturesEntries"],
            [
                {
                    "DisplayName": "Pawsh (x86_64)",
                    "DisplayVersion": version,
                    "ProductCode": "{B3C7F8E2-4D91-4A6F-8E3B-9F2C6D1A5B7E}_is1",
                }
            ],
        )
        self.assertEqual(installers["arm64"]["InstallerSha256"], arm64_sha)
        self.assertEqual(
            installers["arm64"]["AppsAndFeaturesEntries"],
            [
                {
                    "DisplayName": "Pawsh (arm64)",
                    "DisplayVersion": version,
                    "ProductCode": "{B3C7F8E2-4D91-4A6F-8E3B-9F2C6D1A5B7E}_is1",
                }
            ],
        )

        self.assertEqual(en_doc["PackageLocale"], "en-US")
        self.assertEqual(en_doc["License"], "MIT")
        self.assertEqual(zh_doc["PackageLocale"], "zh-CN")
        self.assertIn("终端", zh_doc["ShortDescription"])

    def _assert_valid_aur(
        self,
        pkgbuild: str,
        srcinfo: str,
        *,
        version: str,
        x86_sha: str,
        arm_sha: str,
    ) -> None:
        self.assertIn("pkgname=pawsh-bin\n", pkgbuild)
        self.assertIn(f"pkgver={version.replace('-', '_')}\n", pkgbuild)
        self.assertIn("arch=('x86_64' 'aarch64')\n", pkgbuild)
        self.assertIn("provides=('pawsh')\n", pkgbuild)
        self.assertIn(f"sha256sums_x86_64=('{x86_sha}')\n", pkgbuild)
        self.assertIn(f"sha256sums_aarch64=('{arm_sha}')\n", pkgbuild)
        self.assertIn("package() {\n", pkgbuild)
        self.assertIn('install -Dm755 "${_src}/bin/pawsh" "${pkgdir}/usr/bin/pawsh"', pkgbuild)
        self.assertIn("pawsh.desktop", pkgbuild)
        self.assertIn("pawsh.svg", pkgbuild)
        self.assertIn("LICENSE", pkgbuild)
        self.assertEqual(pkgbuild.count("{"), pkgbuild.count("}"))

        self.assertTrue(srcinfo.startswith("pkgbase = pawsh-bin\n"))
        self.assertIn(f"\tpkgver = {version.replace('-', '_')}\n", srcinfo)
        self.assertIn(f"\tsha256sums_x86_64 = {x86_sha}\n", srcinfo)
        self.assertIn(f"\tsha256sums_aarch64 = {arm_sha}\n", srcinfo)
        self.assertTrue(srcinfo.rstrip().endswith("pkgname = pawsh-bin"))


class OsShellIntegrationTests(unittest.TestCase):
    def test_windows_inno_setup_context_menu_and_bilingual_messages(self) -> None:
        raw_iss = PAWSH_ISS.read_bytes()
        raw_isl = ZH_CN_ISL.read_bytes()
        # Inno Setup 6 Unicode requires UTF-8 BOM on files containing CJK characters.
        self.assertTrue(raw_iss.startswith(b"\xef\xbb\xbf"), "pawsh.iss must have UTF-8 BOM")
        self.assertTrue(
            raw_isl.startswith(b"\xef\xbb\xbf"), "ChineseSimplified.isl must have UTF-8 BOM"
        )

        isl_text = raw_isl.decode("utf-8-sig")
        self.assertIn("LanguageName=简体中文", isl_text)
        self.assertIn("LanguageID=$0804", isl_text)

        iss_text = raw_iss.decode("utf-8-sig")
        self.assertIn('Name: "english"', iss_text)
        self.assertIn(
            'Name: "chinesesimplified"; MessagesFile: "compiler:Default.isl,ChineseSimplified.isl"',
            iss_text,
        )
        self.assertIn("[CustomMessages]", iss_text)
        self.assertIn(
            "english.ExplorerContextMenuTask=Add 'Open in Pawsh here' to Windows Explorer context menu",
            iss_text,
        )
        self.assertIn(
            "chinesesimplified.ExplorerContextMenuTask=在 Windows 资源管理器右键菜单中添加“在此处用 Pawsh 打开”",
            iss_text,
        )
        self.assertIn("english.OpenInPawshHere=Open in Pawsh here", iss_text)
        self.assertIn("chinesesimplified.OpenInPawshHere=在此处用 Pawsh 打开", iss_text)
        self.assertIn(
            'Name: "contextmenu"; Description: "{cm:ExplorerContextMenuTask}"',
            iss_text,
        )

        entries = _parse_inno_registry_entries(iss_text)
        by_key = {
            (
                e["Root"],
                _unescape_inno_quoted(e["Subkey"]),
                _unescape_inno_quoted(e["ValueName"]),
            ): e
            for e in entries
        }

        for base_subkey in (
            r"Software\Classes\Directory\shell\Pawsh",
            r"Software\Classes\Directory\Background\shell\Pawsh",
            r"Software\Classes\Drive\shell\Pawsh",
        ):
            label_entry = by_key[("HKCU", base_subkey, "")]
            self.assertEqual(label_entry["Tasks"], "contextmenu")
            self.assertIn("uninsdeletekey", label_entry["Flags"])
            self.assertEqual(
                _unescape_inno_quoted(label_entry["ValueData"]), "{cm:OpenInPawshHere}"
            )

            icon_entry = by_key[("HKCU", base_subkey, "Icon")]
            self.assertEqual(icon_entry["Tasks"], "contextmenu")
            self.assertIn("uninsdeletekey", icon_entry["Flags"])
            self.assertEqual(
                _unescape_inno_quoted(icon_entry["ValueData"]),
                r'"{app}\pawsh.exe",0',
            )

            cmd_entry = by_key[("HKCU", base_subkey + r"\command", "")]
            self.assertEqual(cmd_entry["Tasks"], "contextmenu")
            self.assertIn("uninsdeletekey", cmd_entry["Flags"])
            cmd_val = _unescape_inno_quoted(cmd_entry["ValueData"])
            self.assertEqual(cmd_val, r'"{app}\pawsh.exe" --cwd "%V"')
            self.assertIn('--cwd "%V"', cmd_val)

    def test_macos_finder_workflow_plist_and_script(self) -> None:
        wf_dir = (
            REPO_ROOT / "packaging" / "macos" / "New Pawsh Tab at Folder.workflow" / "Contents"
        )
        info_bytes = (wf_dir / "Info.plist").read_bytes()
        wflow_bytes = (wf_dir / "document.wflow").read_bytes()

        # Validate both as strict XML and as Apple property lists.
        ET.fromstring(info_bytes)
        ET.fromstring(wflow_bytes)
        info_plist = plistlib.loads(info_bytes)
        wflow_plist = plistlib.loads(wflow_bytes)

        services = info_plist["NSServices"]
        self.assertEqual(len(services), 1)
        svc = services[0]
        self.assertEqual(svc["NSMenuItem"]["default"], "New Pawsh Tab at Folder")
        self.assertEqual(svc["NSMessage"], "runWorkflowAsService")
        self.assertEqual(
            svc["NSRequiredContext"]["NSApplicationIdentifier"], "com.apple.finder"
        )
        self.assertIn("public.folder", svc["NSSendFileTypes"])

        action_params = wflow_plist["actions"][0]["action"]["ActionParameters"]
        # inputMethod=1 passes Finder selection as argv so paths with spaces are preserved intact.
        self.assertEqual(action_params["inputMethod"], 1)
        cmd_str = action_params["COMMAND_STRING"]
        self.assertIn('for target in "$@"', cmd_str)
        self.assertIn('open -na Pawsh --args --cwd "$target"', cmd_str)
        self.assertEqual(
            wflow_plist["workflowMetaData"]["serviceApplicationBundleID"],
            "com.apple.finder",
        )

        install_sh = (REPO_ROOT / "packaging/macos/install-finder-service.sh").read_bytes()
        self.assertNotIn(b"\r\n", install_sh, "Unix shell scripts must use LF line endings")
        install_txt = install_sh.decode("utf-8")
        self.assertTrue(install_txt.startswith("#!/usr/bin/env bash\n"))
        self.assertIn("set -euo pipefail", install_txt)
        self.assertIn("--uninstall", install_txt)
        self.assertIn("New Pawsh Tab at Folder.workflow", install_txt)

    def test_linux_context_menus_metainfo_desktop_and_scripts(self) -> None:
        linux_dir = REPO_ROOT / "packaging" / "linux"

        # 1. Base desktop entry
        desktop = (linux_dir / "pawsh.desktop").read_text(encoding="utf-8")
        self.assertIn("[Desktop Entry]", desktop)
        self.assertIn("Exec=pawsh", desktop)
        self.assertIn("Icon=pawsh", desktop)
        self.assertIn("Comment[zh_CN]=", desktop)

        # 2. AppStream metainfo XML
        meta_xml = ET.fromstring(
            (linux_dir / "io.github.pawsh.Pawsh.metainfo.xml").read_text(encoding="utf-8")
        )
        self.assertEqual(meta_xml.tag, "component")
        self.assertEqual(meta_xml.findtext("id"), "io.github.pawsh.Pawsh")
        self.assertEqual(meta_xml.findtext("project_license"), "MIT")
        self.assertEqual(meta_xml.findtext("provides/binary"), "pawsh")

        # 3. Nautilus Python extension syntax & structure
        nautilus_py = (linux_dir / "nautilus-open-pawsh.py").read_text(encoding="utf-8")
        ast.parse(nautilus_py, filename="nautilus-open-pawsh.py")
        self.assertIn('["pawsh", "--cwd", directory]', nautilus_py)
        self.assertIn("Nautilus.MenuProvider", nautilus_py)
        self.assertIn("Open in Pawsh here", nautilus_py)
        self.assertIn("在此处用 Pawsh 打开", nautilus_py)

        # 4. KDE Dolphin KIO ServiceMenu
        dolphin = (linux_dir / "pawsh-open-here.desktop").read_text(encoding="utf-8")
        self.assertIn("Type=Service", dolphin)
        self.assertIn("MimeType=inode/directory;", dolphin)
        self.assertIn("Exec=pawsh --cwd %f", dolphin)
        self.assertIn("Name[zh_CN]=在此处用 Pawsh 打开", dolphin)

        # 5. Thunar UCA XML snippet
        thunar_xml = ET.fromstring(
            (linux_dir / "thunar-uca-pawsh.xml").read_text(encoding="utf-8")
        )
        self.assertEqual(thunar_xml.tag, "actions")
        action = thunar_xml.find("action")
        assert action is not None
        self.assertEqual(action.findtext("icon"), "pawsh")
        self.assertEqual(action.findtext("name"), "Open in Pawsh here")
        self.assertEqual(action.findtext("command"), "pawsh --cwd %f")
        self.assertIsNotNone(action.find("directories"))
        self.assertTrue((action.findtext("unique-id") or "").strip())

        # 6. nfpm.yaml remains valid YAML
        nfpm_doc = parse_yaml_strict(
            (linux_dir / "nfpm.yaml").read_text(encoding="utf-8"),
            "packaging/linux/nfpm.yaml",
        )
        self.assertEqual(nfpm_doc["name"], "pawsh")
        dsts = {item["dst"] for item in nfpm_doc["contents"]}
        self.assertIn("/usr/share/metainfo/io.github.pawsh.Pawsh.metainfo.xml", dsts)
        self.assertIn("/usr/share/kio/servicemenus/pawsh-open-here.desktop", dsts)

        # 7. Shell scripts LF-only + required flags
        for sh_name in ("install-context-menu.sh", "nautilus-open-pawsh.sh"):
            raw = (linux_dir / sh_name).read_bytes()
            self.assertNotIn(b"\r\n", raw, f"{sh_name} must use LF line endings")
            txt = raw.decode("utf-8")
            self.assertTrue(txt.startswith("#!/usr/bin/env bash\n"))
            self.assertIn("set -euo pipefail", txt)

        installer_txt = (linux_dir / "install-context-menu.sh").read_text(encoding="utf-8")
        for flag in ("--uninstall", "--nautilus", "--dolphin", "--thunar", "--desktop"):
            self.assertIn(flag, installer_txt)

    def test_nautilus_extension_uri_decoding_and_launch_args(self) -> None:
        ext_path = REPO_ROOT / "packaging" / "linux" / "nautilus-open-pawsh.py"

        # Provide minimal fake `gi` and `gi.repository` modules so the extension
        # can be imported and behaviorally tested on any OS (Windows/macOS/Linux).
        fake_gi = types.ModuleType("gi")
        fake_gi.require_version = lambda _ns, _ver: None  # type: ignore[attr-defined]
        fake_repo = types.ModuleType("gi.repository")

        class FakeGObjectBase:
            pass

        class FakeMenuProvider:
            pass

        class FakeMenuItem:
            def __init__(self, **kwargs: Any) -> None:
                self.kwargs = kwargs
                self.callbacks: list[tuple[str, Any, tuple[Any, ...]]] = []

            def connect(self, signal: str, cb: Any, *cb_args: Any) -> None:
                self.callbacks.append((signal, cb, cb_args))

        fake_repo.GObject = types.SimpleNamespace(GObject=FakeGObjectBase)  # type: ignore[attr-defined]
        fake_repo.Nautilus = types.SimpleNamespace(  # type: ignore[attr-defined]
            MenuProvider=FakeMenuProvider, MenuItem=FakeMenuItem
        )

        with mock.patch.dict(
            sys.modules, {"gi": fake_gi, "gi.repository": fake_repo}
        ):
            spec = importlib.util.spec_from_file_location("nautilus_open_pawsh_test", ext_path)
            assert spec is not None and spec.loader is not None
            mod = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(mod)

            with tempfile.TemporaryDirectory() as tmp:
                spaced_dir = Path(tmp) / "my folder with spaces"
                spaced_dir.mkdir()
                uri = spaced_dir.as_uri()

                class FakeFileInfo:
                    def __init__(self, file_uri: str, is_dir: bool) -> None:
                        self._uri = file_uri
                        self._is_dir = is_dir

                    def get_uri(self) -> str:
                        return self._uri

                    def is_directory(self) -> bool:
                        return self._is_dir

                # Remote URI must be skipped cleanly.
                self.assertIsNone(
                    mod._extract_local_directory(FakeFileInfo("sftp://host/tmp", True))
                )

                # Local URI with spaces (via urlparse path) resolves properly on POSIX;
                # test both Nautilus 4.0 (1-arg) and Nautilus 3.0 (2-arg) dispatch.
                ext = mod.OpenInPawshExtension()
                with mock.patch.object(mod, "_extract_local_directory", return_value=str(spaced_dir)):
                    with mock.patch.dict(os.environ, {"LANG": "zh_CN.UTF-8"}, clear=False):
                        items_v4 = ext.get_file_items([FakeFileInfo(uri, True)])
                        self.assertEqual(len(items_v4), 1)
                        self.assertEqual(items_v4[0].kwargs["label"], "在此处用 Pawsh 打开")

                    with mock.patch.dict(
                        os.environ, {"LC_ALL": "en_US.UTF-8", "LANG": "en_US.UTF-8"}, clear=False
                    ):
                        items_v3 = ext.get_background_items(object(), FakeFileInfo(uri, True))
                        self.assertEqual(len(items_v3), 1)
                        self.assertEqual(items_v3[0].kwargs["label"], "Open in Pawsh here")

                    with mock.patch.object(mod.subprocess, "Popen") as popen_mock:
                        sig, cb, cb_args = items_v4[0].callbacks[0]
                        self.assertEqual(sig, "activate")
                        cb(items_v4[0], *cb_args)
                        popen_mock.assert_called_once()
                        launched_argv = popen_mock.call_args.args[0]
                        self.assertEqual(launched_argv, ["pawsh", "--cwd", str(spaced_dir)])

    def test_thunar_uca_merge_and_uninstall_preserves_existing_actions(self) -> None:
        installer_txt = (
            REPO_ROOT / "packaging" / "linux" / "install-context-menu.sh"
        ).read_text(encoding="utf-8")
        match = re.search(r"<<'PY'\n(.*?)\nPY", installer_txt, re.DOTALL)
        assert match is not None, "Expected embedded Python Thunar merge snippet"
        py_snippet = match.group(1)
        snippet_file = REPO_ROOT / "packaging" / "linux" / "thunar-uca-pawsh.xml"

        with tempfile.TemporaryDirectory() as tmp:
            uca_file = Path(tmp) / "xfce4" / "thunar" / "uca.xml"
            uca_file.parent.mkdir(parents=True)
            uca_file.write_text(
                '<?xml version="1.0" encoding="UTF-8"?>\n'
                "<actions>\n"
                "  <action>\n"
                "    <icon>utilities-terminal</icon>\n"
                "    <name>User Custom Action</name>\n"
                "    <unique-id>999999999-1</unique-id>\n"
                "    <command>echo hello</command>\n"
                "    <directories/>\n"
                "  </action>\n"
                "</actions>\n",
                encoding="utf-8",
            )

            # Install twice (idempotency check)
            for _ in range(2):
                proc = subprocess.run(
                    [sys.executable, "-c", py_snippet, "install", str(uca_file), str(snippet_file)],
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertEqual(proc.returncode, 0, proc.stderr)

            root = ET.parse(uca_file).getroot()
            actions = root.findall("action")
            self.assertEqual(len(actions), 2)
            commands = {a.findtext("command") for a in actions}
            self.assertEqual(commands, {"echo hello", "pawsh --cwd %f"})

            # Uninstall must remove ONLY Pawsh's action and preserve user's action.
            proc = subprocess.run(
                [sys.executable, "-c", py_snippet, "uninstall", str(uca_file), str(snippet_file)],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            root_after = ET.parse(uca_file).getroot()
            actions_after = root_after.findall("action")
            self.assertEqual(len(actions_after), 1)
            self.assertEqual(actions_after[0].findtext("command"), "echo hello")


class ReleaseWorkflowValidationTests(unittest.TestCase):
    def test_release_workflow_yaml_and_manifest_steps(self) -> None:
        raw_text = RELEASE_WORKFLOW.read_text(encoding="utf-8")
        workflow = parse_yaml_strict(raw_text, ".github/workflows/release.yml")

        self.assertEqual(workflow["name"], "Release")
        jobs = workflow["jobs"]
        prepare_outputs = jobs["prepare"]["outputs"]
        for out_key in ("publish_homebrew", "publish_winget", "publish_packages_only"):
            self.assertIn(out_key, prepare_outputs)

        publish_steps = jobs["publish"]["steps"]
        step_names = [step.get("name", "") for step in publish_steps]

        gen_release_idx = next(
            i for i, name in enumerate(step_names) if "SHA256SUMS.txt" in name
        )
        gen_pkg_idx = next(
            i for i, name in enumerate(step_names) if "package manager manifests" in name.lower()
        )
        upload_pkg_idx = next(
            i
            for i, step in enumerate(publish_steps)
            if step.get("uses", "").startswith("actions/upload-artifact@")
            and (step.get("with") or {}).get("name") == "package-manifests"
        )
        release_idx = next(
            i for i, name in enumerate(step_names) if "Create or update GitHub Release" in name
        )
        publish_community_idx = next(
            i
            for i, name in enumerate(step_names)
            if "Publish community package manifests" in name
        )

        # Verify pipeline ordering: SHA256SUMS -> generate manifests -> upload artifact -> GH Release -> optional community publish.
        self.assertLess(gen_release_idx, gen_pkg_idx)
        self.assertLess(gen_pkg_idx, upload_pkg_idx)
        self.assertLess(upload_pkg_idx, release_idx)
        self.assertLess(release_idx, publish_community_idx)

        gen_pkg_step = publish_steps[gen_pkg_idx]
        self.assertIn("scripts/generate-package-manifests.py", gen_pkg_step["run"])
        self.assertIn("--checksums-file dist/SHA256SUMS.txt", gen_pkg_step["run"])

        upload_step = publish_steps[upload_pkg_idx]
        self.assertTrue(upload_step["with"].get("include-hidden-files"))

        community_step = publish_steps[publish_community_idx]
        self.assertTrue(community_step.get("continue-on-error"))
        community_env = community_step.get("env") or {}
        for secret_env in (
            "SCOOP_BUCKET_TOKEN",
            "AUR_SSH_PRIVATE_KEY",
            "FLATHUB_TOKEN",
        ):
            self.assertIn(secret_env, community_env)
            self.assertIn("secrets.", str(community_env[secret_env]))

        # Verify dedicated publish-homebrew stage.
        brew_job = jobs["publish-homebrew"]
        self.assertEqual(brew_job["runs-on"], "ubuntu-24.04")
        self.assertEqual(brew_job["needs"], ["prepare", "publish"])
        brew_steps = brew_job["steps"]
        brew_validate = next(s for s in brew_steps if "Validate Homebrew Cask" in s.get("name", ""))
        self.assertIn("ruby -c", brew_validate["run"])
        self.assertIn("Verified Homebrew Cask", brew_validate["run"])
        brew_push = next(s for s in brew_steps if "Push Homebrew Cask" in s.get("name", ""))
        brew_env = brew_push.get("env") or {}
        self.assertIn("secrets.HOMEBREW_TAP_TOKEN", str(brew_env.get("HOMEBREW_TAP_TOKEN")))
        self.assertIn("homebrew-tap", str(brew_env.get("HOMEBREW_TAP_REPO")))
        self.assertIn("Casks/pawsh.rb", brew_push["run"])

        # Verify dedicated publish-winget stage.
        winget_job = jobs["publish-winget"]
        self.assertEqual(winget_job["runs-on"], "windows-latest")
        self.assertEqual(winget_job["needs"], ["prepare", "publish"])
        winget_steps = winget_job["steps"]
        winget_validate = next(s for s in winget_steps if "Validate Winget manifests" in s.get("name", ""))
        self.assertIn("winget validate --manifest", winget_validate["run"])
        winget_submit = next(s for s in winget_steps if "Submit Winget manifests via Komac" in s.get("name", ""))
        winget_env = winget_submit.get("env") or {}
        self.assertIn("secrets.WINGET_GITHUB_TOKEN", str(winget_env.get("WINGET_GITHUB_TOKEN")))
        self.assertEqual(winget_env.get("WINGET_PACKAGE_ID"), "Pawsh.Pawsh")
        self.assertIn("sync-fork", winget_submit["run"])
        self.assertIn("submit 'package-manifests\\winget' --yes", winget_submit["run"])
        self.assertIn("Get-FileHash", winget_submit["run"])

    def test_ci_workflow_runs_package_manifest_tests(self) -> None:
        ci_doc = parse_yaml_strict(
            CI_WORKFLOW.read_text(encoding="utf-8"),
            ".github/workflows/ci.yml",
        )
        tooling_steps = ci_doc["jobs"]["release-tooling"]["steps"]
        combined_runs = "\n".join(str(s.get("run", "")) for s in tooling_steps)
        self.assertIn("scripts/test_package_manifests.py", combined_runs)
        self.assertIn("ruby -c packaging/homebrew/pawsh.rb", combined_runs)


if __name__ == "__main__":
    unittest.main()
