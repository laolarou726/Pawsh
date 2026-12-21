#!/usr/bin/env python3
"""Extract bilingual release notes from CHANGELOG.md / CHANGELOG_CN.md (with git-log fallback)."""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

HEADING_RE = re.compile(
    r"^##\s+\[?([^\s\]]+)\]?(?:\s*[-–—]\s*(\d{4}-\d{2}-\d{2}))?\s*$"
)
SEMVER_RE = re.compile(
    r"^[vV]?([0-9]+)\.([0-9]+)\.([0-9]+)(?:-([0-9A-Za-z.-]+))?$"
)
LINK_DEF_RE = re.compile(r"^\[[^\]]+\]:\s+\S+")
CONVENTIONAL_RE = re.compile(
    r"^([a-zA-Z]+)(?:\(([^)]+)\))?(!)?:\s*(.+)$"
)
SKIP_CI_RE = re.compile(r"\s*\[(?:skip ci|ci skip)\]\s*", re.IGNORECASE)

CATEGORY_ORDER = (
    "feat",
    "fix",
    "perf",
    "refactor",
    "docs",
    "build",
    "other",
)

CATEGORY_LABELS_EN = {
    "feat": "Features",
    "fix": "Bug Fixes",
    "perf": "Performance",
    "refactor": "Improvements",
    "docs": "Documentation",
    "build": "Build & Packaging",
    "other": "Other Changes",
}

CATEGORY_LABELS_ZH = {
    "feat": "新功能",
    "fix": "问题修复",
    "perf": "性能优化",
    "refactor": "改进",
    "docs": "文档更新",
    "build": "构建与打包",
    "other": "其他变更",
}


def parse_bool(raw: str) -> bool:
    return raw.strip().lower() in {"1", "true", "yes"}


def parse_semver_key(
    version: str,
) -> tuple[int, int, int, int, tuple[tuple[int, int | str], ...]] | None:
    """Return a comparable SemVer tuple where 0.4.0 > 0.4.0-beta.1 and 0.10.0 > 0.9.0."""
    match = SEMVER_RE.match(version.strip())
    if not match:
        return None
    major, minor, patch = int(match.group(1)), int(match.group(2)), int(match.group(3))
    pre = match.group(4)
    if not pre:
        return (major, minor, patch, 1, ())
    parts: list[tuple[int, int | str]] = []
    for ident in pre.split("."):
        if ident.isdigit():
            parts.append((0, int(ident)))
        else:
            parts.append((1, ident))
    return (major, minor, patch, 0, tuple(parts))


def normalize_version(raw: str) -> str:
    cleaned = raw.strip()
    if cleaned.startswith(("v", "V")):
        return cleaned[1:]
    return cleaned


def _strip_trailing_link_defs(body: str) -> str:
    lines = body.replace("\r\n", "\n").split("\n")
    while lines and not lines[-1].strip():
        lines.pop()
    while lines and LINK_DEF_RE.match(lines[-1].strip()):
        lines.pop()
        while lines and not lines[-1].strip():
            lines.pop()
    return "\n".join(lines).strip()


def parse_changelog(text: str) -> list[dict[str, str]]:
    """Parse Keep-a-Changelog style version sections, skipping Unreleased."""
    normalized = text.replace("\r\n", "\n")
    entries: list[dict[str, str]] = []
    current_version: str | None = None
    current_date = ""
    buf: list[str] = []

    def flush() -> None:
        nonlocal current_version, current_date, buf
        if current_version is not None:
            body = _strip_trailing_link_defs("\n".join(buf))
            if body:
                entries.append(
                    {
                        "version": current_version,
                        "date": current_date,
                        "body": body,
                    }
                )
        current_version = None
        current_date = ""
        buf = []

    for line in normalized.split("\n"):
        match = HEADING_RE.match(line.strip())
        if match:
            flush()
            raw_ver = match.group(1).strip()
            if raw_ver.lower() == "unreleased":
                continue
            if parse_semver_key(raw_ver) is None:
                continue
            current_version = normalize_version(raw_ver)
            current_date = (match.group(2) or "").strip()
            continue
        if current_version is not None:
            buf.append(line)

    flush()
    return entries


def _run_git(args: list[str], repo_root: Path | None = None) -> str | None:
    cmd = ["git", *args]
    try:
        proc = subprocess.run(
            cmd,
            cwd=str(repo_root) if repo_root else None,
            capture_output=True,
            text=True,
            encoding="utf-8",
            check=False,
        )
    except OSError:
        return None
    if proc.returncode != 0:
        return None
    return proc.stdout


def detect_previous_tag(tag: str, repo_root: Path | None = None) -> str | None:
    """Return the highest SemVer git tag strictly older than `tag`, or highest other tag."""
    out = _run_git(["tag", "-l", "v*.*.*"], repo_root=repo_root)
    if not out:
        return None
    target_key = parse_semver_key(tag)
    parsed: list[tuple[Any, str]] = []
    for line in out.splitlines():
        candidate = line.strip()
        if not candidate or candidate == tag:
            continue
        key = parse_semver_key(candidate)
        if key is not None:
            parsed.append((key, candidate))
    if not parsed:
        return None
    if target_key is not None:
        older = [(k, t) for k, t in parsed if k < target_key]
        if older:
            older.sort(key=lambda item: item[0])
            return older[-1][1]
        return None
    parsed.sort(key=lambda item: item[0])
    return parsed[-1][1]


def classify_commit_type(commit_type: str) -> str:
    lowered = commit_type.lower()
    if lowered == "feat":
        return "feat"
    if lowered == "fix":
        return "fix"
    if lowered == "perf":
        return "perf"
    if lowered == "refactor":
        return "refactor"
    if lowered == "docs":
        return "docs"
    if lowered in {"ci", "build", "chore"}:
        return "build"
    return "other"


def format_notes_from_commit_lines(lines: list[str]) -> tuple[str, str]:
    """Group `<full_sha>\x1f<subject>` lines into EN and ZH-CN Markdown release notes."""
    buckets: dict[str, list[str]] = {cat: [] for cat in CATEGORY_ORDER}

    for raw_line in lines:
        line = raw_line.strip()
        if not line or "\x1f" not in line:
            continue
        full_sha, subject = line.split("\x1f", 1)
        short_sha = full_sha.strip()[:7]
        subject = SKIP_CI_RE.sub(" ", subject).strip()
        if not subject:
            continue

        lower_subject = subject.lower()
        if lower_subject.startswith("chore(release):") or lower_subject.startswith(
            "style(fmt):"
        ):
            continue

        match = CONVENTIONAL_RE.match(subject)
        if match:
            ctype, scope, breaking, desc = match.groups()
            cat = classify_commit_type(ctype)
            prefix = "**BREAKING**: " if breaking else ""
            scope_str = f"**{scope.strip()}**: " if scope and scope.strip() else ""
            bullet = f"- {prefix}{scope_str}{desc.strip()} (`{short_sha}`)"
        else:
            cat = "other"
            bullet = f"- {subject} (`{short_sha}`)"
        buckets[cat].append(bullet)

    en_sections: list[str] = []
    zh_sections: list[str] = []
    for cat in CATEGORY_ORDER:
        items = buckets[cat]
        if not items:
            continue
        en_sections.append(f"### {CATEGORY_LABELS_EN[cat]}\n\n" + "\n".join(items))
        zh_sections.append(f"### {CATEGORY_LABELS_ZH[cat]}\n\n" + "\n".join(items))

    if not en_sections:
        return (
            "### Maintenance\n\n- Maintenance and stability improvements.",
            "### 维护\n\n- 常规维护与稳定性改进。",
        )

    return "\n\n".join(en_sections), "\n\n".join(zh_sections)


def generate_notes_from_commits(
    tag: str,
    prev_tag: str | None,
    repo_root: Path | None = None,
) -> tuple[str, str]:
    """Generate bilingual fallback release notes from Conventional Commits in git history."""
    ref_exists = _run_git(["rev-parse", "--verify", "--quiet", tag], repo_root=repo_root)
    target_ref = tag if ref_exists and ref_exists.strip() else "HEAD"
    rev_range = f"{prev_tag}..{target_ref}" if prev_tag else target_ref
    out = _run_git(
        ["log", "--no-merges", "--pretty=format:%H%x1f%s", rev_range],
        repo_root=repo_root,
    )
    if not out:
        return format_notes_from_commit_lines([])
    return format_notes_from_commit_lines(out.splitlines())


def extract_summary(markdown: str, max_len: int = 160) -> str:
    """Extract a concise single-line plain-text summary from release-notes Markdown."""
    in_comment = False
    for raw_line in markdown.replace("\r\n", "\n").splitlines():
        line = raw_line.strip()
        if not line:
            continue
        if in_comment:
            if "-->" in line:
                in_comment = False
            continue
        if line.startswith("<!--"):
            if "-->" not in line:
                in_comment = True
            continue
        if (
            line.startswith("#")
            or line == "---"
            or line.startswith("<details")
            or line.startswith("</details")
            or line.startswith("<summary")
        ):
            continue
        line = re.sub(r"^[-*•]\s+", "", line)
        line = re.sub(r"\[([^\]]+)\]\([^)]+\)", r"\1", line)
        line = line.replace("**", "").replace("__", "").replace("`", "")
        line = re.sub(r"\s+", " ", line).strip()
        if not line:
            continue
        if len(line) <= max_len:
            return line
        return line[: max_len - 1].rstrip() + "…"
    return ""


def _read_optional_file(path: Path | None) -> str:
    if path is None or not path.is_file():
        return ""
    return path.read_text(encoding="utf-8")


def build_release_notes_payload(
    *,
    version: str,
    tag: str,
    repo: str,
    prerelease: bool,
    published_at: str,
    changelog_en_text: str,
    changelog_zh_text: str,
    prev_tag: str | None = None,
    custom_notes_en: str | None = None,
    custom_notes_zh: str | None = None,
    repo_root: Path | None = None,
) -> dict[str, Any]:
    """Build the canonical bilingual release-notes.json payload."""
    en_entries = parse_changelog(changelog_en_text)
    zh_entries = parse_changelog(changelog_zh_text)

    en_by_ver = {e["version"]: e for e in en_entries}
    zh_by_ver = {e["version"]: e for e in zh_entries}

    norm_ver = normalize_version(version)
    custom_en = (custom_notes_en or "").strip()
    custom_zh = (custom_notes_zh or "").strip()

    commit_fallback: tuple[str, str] | None = None

    def get_commit_fallback() -> tuple[str, str]:
        nonlocal commit_fallback
        if commit_fallback is None:
            commit_fallback = generate_notes_from_commits(
                tag, prev_tag, repo_root=repo_root
            )
        return commit_fallback

    if custom_en:
        notes_en = custom_en
        source_en = "custom"
    elif norm_ver in en_by_ver:
        notes_en = en_by_ver[norm_ver]["body"]
        source_en = "changelog"
    else:
        notes_en, _ = get_commit_fallback()
        source_en = "git-log"

    if custom_zh:
        notes_zh = custom_zh
        source_zh = "custom"
    elif norm_ver in zh_by_ver:
        notes_zh = zh_by_ver[norm_ver]["body"]
        source_zh = "changelog"
    elif source_en in {"custom", "changelog"}:
        notes_zh = notes_en
        source_zh = "fallback-en"
    else:
        _, notes_zh = get_commit_fallback()
        source_zh = "git-log"

    date = ""
    if norm_ver in en_by_ver and en_by_ver[norm_ver]["date"]:
        date = en_by_ver[norm_ver]["date"]
    elif norm_ver in zh_by_ver and zh_by_ver[norm_ver]["date"]:
        date = zh_by_ver[norm_ver]["date"]
    elif published_at:
        date = published_at[:10]

    release_url = f"https://github.com/{repo}/releases/tag/{tag}"
    compare_url = (
        f"https://github.com/{repo}/compare/{prev_tag}...{tag}" if prev_tag else None
    )

    all_versions = set(en_by_ver.keys()) | set(zh_by_ver.keys()) | {norm_ver}

    def sort_key(ver: str) -> tuple[Any, ...]:
        parsed = parse_semver_key(ver)
        return (1, parsed) if parsed is not None else (0, (0, 0, 0, 0, ()))

    releases: list[dict[str, Any]] = []
    for ver in sorted(all_versions, key=sort_key, reverse=True):
        ver_tag = f"v{ver}"
        if ver == norm_ver:
            ver_en = notes_en
            ver_zh = notes_zh
            ver_date = date
        else:
            e_en = en_by_ver.get(ver)
            e_zh = zh_by_ver.get(ver)
            ver_en = e_en["body"] if e_en else (e_zh["body"] if e_zh else "")
            ver_zh = e_zh["body"] if e_zh else ver_en
            ver_date = (
                (e_en["date"] if e_en and e_en["date"] else "")
                or (e_zh["date"] if e_zh and e_zh["date"] else "")
            )
        releases.append(
            {
                "version": ver,
                "tag": ver_tag,
                "date": ver_date,
                "releaseUrl": f"https://github.com/{repo}/releases/tag/{ver_tag}",
                "notes": {
                    "en": ver_en,
                    "zh-CN": ver_zh,
                },
            }
        )

    current: dict[str, Any] = {
        "version": norm_ver,
        "tag": tag,
        "date": date,
        "prerelease": prerelease,
        "releaseUrl": release_url,
        "compareUrl": compare_url,
        "previousTag": prev_tag,
        "summary": {
            "en": extract_summary(notes_en),
            "zh-CN": extract_summary(notes_zh),
        },
        "notes": {
            "en": notes_en,
            "zh-CN": notes_zh,
        },
        "source": {
            "en": source_en,
            "zh-CN": source_zh,
        },
    }

    return {
        "schemaVersion": 1,
        "name": "Pawsh",
        "latestVersion": norm_ver,
        "latestTag": tag,
        "generatedAt": published_at,
        "current": current,
        "releases": releases,
    }


def _write_text(path_str: str, content: str) -> None:
    path = Path(path_str)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8", newline="\n")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--version", required=True, help="SemVer version without leading v (e.g. 0.4.0)"
    )
    parser.add_argument("--tag", required=True, help="Git release tag (e.g. v0.4.0)")
    parser.add_argument("--repo", default="laolarou726/Pawsh", help="GitHub owner/repo")
    parser.add_argument(
        "--prerelease", default="false", help="Whether this release is a prerelease"
    )
    parser.add_argument(
        "--published-at", default="", help="ISO-8601 UTC timestamp (optional)"
    )
    parser.add_argument(
        "--changelog-en", default="CHANGELOG.md", help="Path to English CHANGELOG.md"
    )
    parser.add_argument(
        "--changelog-zh",
        default="CHANGELOG_CN.md",
        help="Path to Simplified Chinese CHANGELOG_CN.md",
    )
    parser.add_argument(
        "--prev-tag", default="", help="Explicit previous git tag override"
    )
    parser.add_argument(
        "--custom-notes-en", default="", help="Optional custom English notes override"
    )
    parser.add_argument(
        "--custom-notes-zh", default="", help="Optional custom Chinese notes override"
    )
    parser.add_argument("--json-out", help="Write full release-notes.json payload")
    parser.add_argument("--en-out", help="Write current English notes Markdown")
    parser.add_argument("--zh-out", help="Write current zh-CN notes Markdown")
    parser.add_argument("--date-out", help="Write current release date string")
    parser.add_argument(
        "--validate-changelog",
        action="store_true",
        help="Fail if CHANGELOG.md or CHANGELOG_CN.md lacks an entry for --version",
    )
    args = parser.parse_args()

    norm_ver = normalize_version(args.version)
    if parse_semver_key(norm_ver) is None:
        print(f"Error: invalid SemVer version '{args.version}'", file=sys.stderr)
        return 1

    changelog_en_text = _read_optional_file(Path(args.changelog_en))
    changelog_zh_text = _read_optional_file(Path(args.changelog_zh))

    if args.validate_changelog:
        en_versions = {e["version"] for e in parse_changelog(changelog_en_text)}
        zh_versions = {e["version"] for e in parse_changelog(changelog_zh_text)}
        missing: list[str] = []
        if norm_ver not in en_versions:
            missing.append(f"{args.changelog_en} (missing [{norm_ver}])")
        if norm_ver not in zh_versions:
            missing.append(f"{args.changelog_zh} (missing [{norm_ver}])")
        if missing:
            print("Error: changelog validation failed:", file=sys.stderr)
            for item in missing:
                print(f"  - {item}", file=sys.stderr)
            return 1

    published_at = args.published_at.strip() or datetime.now(timezone.utc).strftime(
        "%Y-%m-%dT%H:%M:%SZ"
    )
    prev_tag = args.prev_tag.strip() or detect_previous_tag(args.tag)

    payload = build_release_notes_payload(
        version=norm_ver,
        tag=args.tag,
        repo=args.repo,
        prerelease=parse_bool(args.prerelease),
        published_at=published_at,
        changelog_en_text=changelog_en_text,
        changelog_zh_text=changelog_zh_text,
        prev_tag=prev_tag,
        custom_notes_en=args.custom_notes_en,
        custom_notes_zh=args.custom_notes_zh,
    )

    current = payload["current"]
    if args.json_out:
        _write_text(args.json_out, json.dumps(payload, indent=2, ensure_ascii=False) + "\n")
    if args.en_out:
        _write_text(args.en_out, current["notes"]["en"] + "\n")
    if args.zh_out:
        _write_text(args.zh_out, current["notes"]["zh-CN"] + "\n")
    if args.date_out:
        _write_text(args.date_out, current["date"] + "\n")

    print(
        f"Extracted release notes for {args.tag} "
        f"(en={current['source']['en']}, zh-CN={current['source']['zh-CN']}, "
        f"history={len(payload['releases'])})"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
