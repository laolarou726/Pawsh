"""Unit tests for extract-release-notes.py and generate-release-manifest.py."""

from __future__ import annotations

import importlib.util
import json
import subprocess
import sys
import tempfile
import tomllib
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
EXTRACT_SCRIPT = REPO_ROOT / "scripts" / "extract-release-notes.py"
MANIFEST_SCRIPT = REPO_ROOT / "scripts" / "generate-release-manifest.py"


def _load_module(name: str, path: Path):
    spec = importlib.util.spec_from_file_location(name, path)
    assert spec and spec.loader
    mod = importlib.util.module_from_spec(spec)
    sys.modules[name] = mod
    spec.loader.exec_module(mod)
    return mod


extract_mod = _load_module("extract_release_notes", EXTRACT_SCRIPT)
manifest_mod = _load_module("generate_release_manifest", MANIFEST_SCRIPT)


class ReleaseNotesTests(unittest.TestCase):
    def test_real_changelogs_cover_history_and_cargo_version(self) -> None:
        cargo = tomllib.loads((REPO_ROOT / "Cargo.toml").read_text(encoding="utf-8"))
        cargo_ver = cargo["workspace"]["package"]["version"]

        en_entries = extract_mod.parse_changelog(
            (REPO_ROOT / "CHANGELOG.md").read_text(encoding="utf-8")
        )
        zh_entries = extract_mod.parse_changelog(
            (REPO_ROOT / "CHANGELOG_CN.md").read_text(encoding="utf-8")
        )
        en_versions = {e["version"]: e for e in en_entries}
        zh_versions = {e["version"]: e for e in zh_entries}

        for ver in ("0.1.0", "0.2.0", "0.3.0", "0.4.0", cargo_ver):
            self.assertIn(ver, en_versions)
            self.assertIn(ver, zh_versions)
            self.assertTrue(en_versions[ver]["body"].strip())
            self.assertTrue(zh_versions[ver]["body"].strip())
            self.assertTrue(en_versions[ver]["date"])
            self.assertEqual(en_versions[ver]["date"], zh_versions[ver]["date"])

    def test_semver_sorting_handles_multi_digit_and_prerelease(self) -> None:
        versions = ["0.9.0", "0.10.0", "0.4.0-beta.1", "0.4.0", "0.4.0-alpha.2", "0.4.0-alpha.10"]
        sorted_desc = sorted(versions, key=extract_mod.parse_semver_key, reverse=True)
        self.assertEqual(
            sorted_desc,
            ["0.10.0", "0.9.0", "0.4.0", "0.4.0-beta.1", "0.4.0-alpha.10", "0.4.0-alpha.2"],
        )

    def test_conventional_commits_fallback_groups_and_skips_noise(self) -> None:
        lines = [
            "abcdef1234567\x1fchore(release): bump workspace version to 0.5.0",
            "1111111222222\x1fstyle(fmt): format workspace with rustfmt",
            "2222222333333\x1ffeat(tabs)!: redesign group drag protocol [skip ci]",
            "3333333444444\x1ffix(ssh): preserve keepalive timer",
            "4444444555555\x1fdocs: update release manifest spec",
            "5555555666666\x1fperf(term): avoid extra snapshot clone",
        ]
        en_md, zh_md = extract_mod.format_notes_from_commit_lines(lines)
        self.assertNotIn("bump workspace version", en_md)
        self.assertNotIn("format workspace", en_md)
        self.assertNotIn("[skip ci]", en_md)
        self.assertIn("### Features", en_md)
        self.assertIn("**BREAKING**: **tabs**: redesign group drag protocol (`2222222`)", en_md)
        self.assertIn("### Bug Fixes", en_md)
        self.assertIn("### Performance", en_md)
        self.assertIn("### Documentation", en_md)
        self.assertIn("### 新功能", zh_md)
        self.assertIn("### 问题修复", zh_md)

    def test_extract_summary_strips_markdown_and_truncates(self) -> None:
        md = "## Highlights\n\n- **Tab Groups** (`pawsh.tabs`) and [Console Search](https://pawsh.larou.io)!\n"
        self.assertEqual(
            extract_mod.extract_summary(md),
            "Tab Groups (pawsh.tabs) and Console Search!",
        )
        long_md = "- " + "a" * 200
        summary = extract_mod.extract_summary(long_md, max_len=40)
        self.assertEqual(len(summary), 40)
        self.assertTrue(summary.endswith("…"))

    def test_generate_release_manifest_with_bilingual_notes(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            dist_dir = tmp_path / "dist"
            dist_dir.mkdir()
            version = "0.4.0"
            tag = "v0.4.0"
            for asset in manifest_mod.build_expected_assets(version):
                (dist_dir / asset["filename"]).write_bytes(b"pawsh-test-payload")

            notes_payload = extract_mod.build_release_notes_payload(
                version=version,
                tag=tag,
                repo="laolarou726/Pawsh",
                prerelease=False,
                published_at="2026-12-21T08:00:00Z",
                changelog_en_text=(REPO_ROOT / "CHANGELOG.md").read_text(encoding="utf-8"),
                changelog_zh_text=(REPO_ROOT / "CHANGELOG_CN.md").read_text(encoding="utf-8"),
                prev_tag="v0.3.0",
            )
            notes_in = tmp_path / "notes.json"
            notes_in.write_text(json.dumps(notes_payload, ensure_ascii=False), encoding="utf-8")
            body_out = tmp_path / "release-body.md"

            proc = subprocess.run(
                [
                    sys.executable,
                    str(MANIFEST_SCRIPT),
                    "--dist-dir",
                    str(dist_dir),
                    "--version",
                    version,
                    "--tag",
                    tag,
                    "--repo",
                    "laolarou726/Pawsh",
                    "--prerelease",
                    "false",
                    "--published-at",
                    "2026-12-21T08:00:00Z",
                    "--release-notes-json",
                    str(notes_in),
                    "--notes-out",
                    str(body_out),
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)

            sums_lines = (dist_dir / "SHA256SUMS.txt").read_text(encoding="utf-8").splitlines()
            self.assertEqual(len(sums_lines), 14)

            manifest = json.loads((dist_dir / "release-manifest.json").read_text(encoding="utf-8"))
            self.assertEqual(manifest["schemaVersion"], 1)
            self.assertEqual(len(manifest["assets"]), 14)
            self.assertIn("releaseNotes", manifest)
            self.assertIn("releaseNotesI18n", manifest)
            self.assertIn("en", manifest["releaseNotesI18n"])
            self.assertIn("zh-CN", manifest["releaseNotesI18n"])
            self.assertIn("summary", manifest)
            self.assertIn("summaryI18n", manifest)
            self.assertTrue(manifest["releaseNotesUrl"].endswith("/release-notes.json"))
            self.assertIn("/compare/v0.3.0...v0.4.0", manifest["compareUrl"])

            archive = json.loads((dist_dir / "release-notes.json").read_text(encoding="utf-8"))
            self.assertEqual(archive["schemaVersion"], 1)
            self.assertEqual(archive["latestVersion"], "0.4.0")
            self.assertGreaterEqual(len(archive["releases"]), 4)

            body = body_out.read_text(encoding="utf-8")
            self.assertTrue(body.startswith("## What's New in Pawsh `v0.4.0`"))
            self.assertIn("<!-- pawsh:notes:en:start -->", body)
            self.assertIn("<!-- pawsh:notes:en:end -->", body)
            self.assertIn("<!-- pawsh:notes:zh-CN:start -->", body)
            self.assertIn("<!-- pawsh:notes:zh-CN:end -->", body)
            self.assertIn("<details>", body)
            self.assertIn("**Full Changelog**:", body)
            self.assertLess(body.index("What's New"), body.index("\n---\n"))
            self.assertLess(body.index("\n---\n"), body.index("## Downloads — Pawsh `v0.4.0`"))

            # When EN == ZH-CN, collapsible <details> block must be omitted
            same_notes = extract_mod.build_release_notes_payload(
                version=version,
                tag=tag,
                repo="laolarou726/Pawsh",
                prerelease=False,
                published_at="2026-12-21T08:00:00Z",
                changelog_en_text="## [0.4.0] - 2026-12-21\n\n- English only note\n",
                changelog_zh_text="",
                prev_tag="v0.3.0",
            )
            rendered = manifest_mod.render_markdown(
                version,
                tag,
                "https://github.com/laolarou726/Pawsh/releases/tag/v0.4.0",
                "https://github.com/laolarou726/Pawsh/releases/download/v0.4.0/SHA256SUMS.txt",
                manifest["assets"],
                notes_doc=same_notes,
                manifest_url=manifest["releaseNotesUrl"].replace("release-notes.json", "release-manifest.json"),
                release_notes_url=manifest["releaseNotesUrl"],
            )
            self.assertNotIn("<details>", rendered)
            self.assertIn("<!-- pawsh:notes:en:start -->", rendered)


if __name__ == "__main__":
    unittest.main()
