#!/usr/bin/env python3
"""Verify crate/plugin counts and plugin inventory coverage in Pawsh docs.

Derives exact workspace counts and plugin IDs from ``Cargo.toml`` (and each
plugin crate's ``PLUGIN_ID`` declaration) and verifies that ``README.md``,
``README_CN.md``, and ``docs/architecture.md`` agree with zero stale numbers
and zero undocumented built-in plugins.
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
from pathlib import Path
import re
import sys
import tomllib


@dataclass(frozen=True)
class PluginInfo:
    crate_name: str
    member_path: str
    plugin_id: str


@dataclass(frozen=True)
class WorkspaceInventory:
    core_crates: tuple[str, ...]
    plugins: tuple[PluginInfo, ...]
    total_crates: int


@dataclass(frozen=True)
class CountMismatch:
    file: str
    line: int
    kind: str
    found: int
    expected: int
    excerpt: str


PLUGIN_ID_CONST_RE = re.compile(
    r'pub\s+const\s+PLUGIN_ID\s*:\s*&str\s*=\s*"([^"]+)"'
)
PLUGIN_MANIFEST_ID_RE = re.compile(
    r'id\s*:\s*PluginId::(?:new|from)\(\s*"([^"]+)"\s*\)'
)

# English README plugin count patterns (capture group 1 = integer count).
README_EN_PLUGIN_COUNT_PATTERNS: tuple[re.Pattern[str], ...] = (
    re.compile(r"Plugins-(\d+)%20Built--in"),
    re.compile(r'alt="(\d+)\s+Modular\s+Plugins"', re.IGNORECASE),
    re.compile(
        r"\*{0,2}(\d+)\*{0,2}\s+(?:(?:modular|toggleable|optional|built-in|feature-gated)\s+){1,3}(?:plugin\s+crates?|plugins?)\b",
        re.IGNORECASE,
    ),
    re.compile(
        r"\ball\s+\*{0,2}(\d+)\*{0,2}\s+(?:(?:modular|toggleable|optional|built-in|feature-gated)\s+)*(?:plugin\s+crates?|plugins?)\b",
        re.IGNORECASE,
    ),
    re.compile(
        r"\*{0,2}(\d+)\*{0,2}\s+plugin\s+crates?\b",
        re.IGNORECASE,
    ),
)

# Chinese README plugin count patterns (capture group 1 = integer count).
README_CN_PLUGIN_COUNT_PATTERNS: tuple[re.Pattern[str], ...] = (
    re.compile(r"Plugins-(\d+)%20Built--in"),
    re.compile(r'alt="(\d+)\s*个内置插件"'),
    re.compile(
        r"\*{0,2}(\d+)\*{0,2}\s*个(?:可随时开关的)?(?:内置|可选|模块化)?(?:插件|模块)"
    ),
)

# Architecture doc plugin count patterns (capture group 1 = integer count).
ARCH_PLUGIN_COUNT_PATTERNS: tuple[re.Pattern[str], ...] = (
    re.compile(
        r"\*{0,2}(\d+)\*{0,2}\s+(?:(?:toggleable|optional|built-in|Layer-3|feature-gated|workspace)\s+){1,4}(?:plugin\s+crates?|plugins?)\b",
        re.IGNORECASE,
    ),
    re.compile(
        r"\ball\s+\*{0,2}(\d+)\*{0,2}\s+(?:(?:toggleable|optional|built-in|Layer-3|feature-gated|workspace)\s+)*(?:plugin\s+crates?|plugins?)\b",
        re.IGNORECASE,
    ),
    re.compile(r"Built-in\s+Plugins\s*[—-]\s*(\d+)\s+crates\b", re.IGNORECASE),
    re.compile(
        r"`plugins/pawsh-plugin-\*`\s*,?\s*\(?(\d+)\s+crates?\)?", re.IGNORECASE
    ),
    re.compile(r"\+\s*\*{0,2}(\d+)\*{0,2}\s+Plugins\b"),
)

# Core crate count patterns across EN README & architecture doc.
CORE_CRATE_COUNT_PATTERNS_EN: tuple[re.Pattern[str], ...] = (
    re.compile(r"\*{0,2}(\d+)\*{0,2}\s+core\s+crates?\b", re.IGNORECASE),
    re.compile(r"\*{0,2}(\d+)\*{0,2}\s+`crates/\*`\s+crates?\b", re.IGNORECASE),
    re.compile(r"\(\*{0,2}(\d+)\*{0,2}\s+Core\s+\+"),
)

# Core crate count patterns in Chinese README.
CORE_CRATE_COUNT_PATTERNS_CN: tuple[re.Pattern[str], ...] = (
    re.compile(r"\*{0,2}(\d+)\*{0,2}\s*个核心\s*crate", re.IGNORECASE),
)

# Total workspace crate count patterns across EN README & architecture doc.
WORKSPACE_CRATE_COUNT_PATTERNS_EN: tuple[re.Pattern[str], ...] = (
    re.compile(r"\*{0,2}(\d+)\*{0,2}-crate\s+workspace\b", re.IGNORECASE),
    re.compile(
        r"\*{0,2}(\d+)\*{0,2}\s+(?:total\s+)?workspace\s+crates?\b",
        re.IGNORECASE,
    ),
    re.compile(r"Workspace\s+DAG\s*\((\d+)\s+Crates\)", re.IGNORECASE),
    re.compile(r"=\s*\*{0,2}(\d+)\*{0,2}\s+Crates\b", re.IGNORECASE),
)

# Total workspace crate count patterns in Chinese README.
WORKSPACE_CRATE_COUNT_PATTERNS_CN: tuple[re.Pattern[str], ...] = (
    re.compile(r"(?:工作区共|共)\s*\*{0,2}(\d+)\*{0,2}\s*个\s*crate", re.IGNORECASE),
)


def _resolve_plugin_id(repo_root: Path, member_path: str, crate_name: str) -> str:
    """Extract canonical plugin ID from ``plugins/<crate>/src`` with deterministic fallback."""
    plugin_src = repo_root / member_path / "src"
    candidates: list[Path] = []
    lib_rs = plugin_src / "lib.rs"
    if lib_rs.is_file():
        candidates.append(lib_rs)
    if plugin_src.is_dir():
        for rs_file in sorted(plugin_src.rglob("*.rs")):
            if rs_file != lib_rs:
                candidates.append(rs_file)

    for rs_file in candidates:
        text = rs_file.read_text(encoding="utf-8", errors="ignore")
        match = PLUGIN_ID_CONST_RE.search(text)
        if match:
            return match.group(1)

    for rs_file in candidates:
        text = rs_file.read_text(encoding="utf-8", errors="ignore")
        if "PluginManifest" in text:
            match = PLUGIN_MANIFEST_ID_RE.search(text)
            if match:
                return match.group(1)

    slug = crate_name.removeprefix("pawsh-plugin-").replace("-", "_")
    return f"pawsh.{slug}"


def load_workspace_inventory(repo_root: Path) -> WorkspaceInventory:
    """Parse ``[workspace].members`` from ``Cargo.toml``."""
    cargo_toml = repo_root / "Cargo.toml"
    if not cargo_toml.is_file():
        raise FileNotFoundError(f"Cargo.toml not found at {cargo_toml}")

    with cargo_toml.open("rb") as fh:
        data = tomllib.load(fh)

    members = data.get("workspace", {}).get("members", [])
    if not isinstance(members, list) or not members:
        raise ValueError("Cargo.toml [workspace].members is empty or missing")

    core_crates: list[str] = []
    plugins: list[PluginInfo] = []

    for member in members:
        if not isinstance(member, str):
            continue
        norm = member.strip().rstrip("/")
        crate_name = Path(norm).name
        if norm.startswith("crates/"):
            core_crates.append(crate_name)
        elif norm.startswith("plugins/"):
            plugin_id = _resolve_plugin_id(repo_root, norm, crate_name)
            plugins.append(
                PluginInfo(
                    crate_name=crate_name,
                    member_path=norm,
                    plugin_id=plugin_id,
                )
            )

    return WorkspaceInventory(
        core_crates=tuple(core_crates),
        plugins=tuple(plugins),
        total_crates=len(members),
    )


def _check_count_patterns(
    rel_path: str,
    text: str,
    kind: str,
    expected: int,
    patterns: tuple[re.Pattern[str], ...],
    require_at_least_one: bool = True,
) -> tuple[list[str], int]:
    errors: list[str] = []
    seen_spans: set[tuple[int, int]] = set()
    match_count = 0

    for line_no, line in enumerate(text.splitlines(), start=1):
        for pat in patterns:
            for match in pat.finditer(line):
                span = (line_no, match.start(1))
                if span in seen_spans:
                    continue
                seen_spans.add(span)
                match_count += 1
                found = int(match.group(1))
                if found != expected:
                    errors.append(
                        f"{rel_path}:{line_no}: stale {kind} count `{found}` "
                        f"(expected `{expected}` from Cargo.toml) in: {line.strip()}"
                    )

    if require_at_least_one and match_count == 0:
        errors.append(
            f"{rel_path}: no {kind} count mention found (expected `{expected}` from Cargo.toml)"
        )
    return errors, match_count


def _contains_identifier(text: str, ident: str) -> bool:
    pat = re.compile(
        rf"(?<![A-Za-z0-9_.-]){re.escape(ident)}(?![A-Za-z0-9_.-])"
    )
    return pat.search(text) is not None


def verify_docs(repo_root: Path) -> tuple[WorkspaceInventory, list[str]]:
    """Run all crate/plugin count and plugin coverage checks on ``repo_root``."""
    inv = load_workspace_inventory(repo_root)
    errors: list[str] = []

    expected_core = len(inv.core_crates)
    expected_plugins = len(inv.plugins)
    expected_total = inv.total_crates

    doc_specs = [
        (
            "README.md",
            README_EN_PLUGIN_COUNT_PATTERNS,
            CORE_CRATE_COUNT_PATTERNS_EN,
            WORKSPACE_CRATE_COUNT_PATTERNS_EN,
            False,  # check core/plugin crate names? (README checks plugin IDs)
        ),
        (
            "README_CN.md",
            README_CN_PLUGIN_COUNT_PATTERNS,
            CORE_CRATE_COUNT_PATTERNS_CN,
            WORKSPACE_CRATE_COUNT_PATTERNS_CN,
            False,
        ),
        (
            "docs/architecture.md",
            ARCH_PLUGIN_COUNT_PATTERNS,
            CORE_CRATE_COUNT_PATTERNS_EN,
            WORKSPACE_CRATE_COUNT_PATTERNS_EN,
            True,  # architecture doc must list every core crate + plugin crate + plugin ID
        ),
    ]

    for (
        rel_path,
        plugin_pats,
        core_pats,
        total_pats,
        require_crate_names,
    ) in doc_specs:
        doc_path = repo_root / rel_path
        if not doc_path.is_file():
            errors.append(f"{rel_path}: required documentation file is missing")
            continue

        text = doc_path.read_text(encoding="utf-8")

        errs, _ = _check_count_patterns(
            rel_path,
            text,
            "built-in plugin",
            expected_plugins,
            plugin_pats,
            require_at_least_one=True,
        )
        errors.extend(errs)

        errs, _ = _check_count_patterns(
            rel_path,
            text,
            "core crate",
            expected_core,
            core_pats,
            require_at_least_one=True,
        )
        errors.extend(errs)

        errs, _ = _check_count_patterns(
            rel_path,
            text,
            "workspace crate",
            expected_total,
            total_pats,
            require_at_least_one=True,
        )
        errors.extend(errs)

        # Verify every built-in plugin ID is documented.
        missing_plugin_ids = [
            p.plugin_id
            for p in inv.plugins
            if not _contains_identifier(text, p.plugin_id)
        ]
        if missing_plugin_ids:
            errors.append(
                f"{rel_path}: missing {len(missing_plugin_ids)} built-in plugin ID(s): "
                + ", ".join(missing_plugin_ids)
            )

        if require_crate_names:
            missing_core_crates = [
                c
                for c in inv.core_crates
                if not _contains_identifier(text, c)
            ]
            if missing_core_crates:
                errors.append(
                    f"{rel_path}: missing {len(missing_core_crates)} core crate name(s): "
                    + ", ".join(missing_core_crates)
                )

            missing_plugin_crates = [
                p.crate_name
                for p in inv.plugins
                if not _contains_identifier(text, p.crate_name)
            ]
            if missing_plugin_crates:
                errors.append(
                    f"{rel_path}: missing {len(missing_plugin_crates)} plugin crate name(s): "
                    + ", ".join(missing_plugin_crates)
                )

    return inv, errors


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description=(
            "Verify that README.md, README_CN.md, and docs/architecture.md "
            "match Cargo.toml workspace crate and built-in plugin counts."
        )
    )
    parser.add_argument(
        "--root",
        type=Path,
        default=Path(__file__).resolve().parents[1],
        help="Repository root directory (defaults to script's parent repo root).",
    )
    args = parser.parse_args(argv)

    try:
        inv, errors = verify_docs(args.root.resolve())
    except (FileNotFoundError, ValueError, tomllib.TOMLDecodeError) as exc:
        print(f"ERROR: failed to read Cargo.toml inventory: {exc}", file=sys.stderr)
        return 2

    if errors:
        print(
            f"FAILED: documentation drift detected against Cargo.toml "
            f"({len(inv.core_crates)} core crates, {len(inv.plugins)} built-in plugins, "
            f"{inv.total_crates} total workspace crates):",
            file=sys.stderr,
        )
        for err in errors:
            print(f"  - {err}", file=sys.stderr)
        return 1

    print(
        f"OK: Cargo.toml ({len(inv.core_crates)} core crates, {len(inv.plugins)} built-in plugins, "
        f"{inv.total_crates} workspace crates) matches README.md, README_CN.md, and "
        f"docs/architecture.md ({len(inv.plugins)}/{len(inv.plugins)} plugins documented)."
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
