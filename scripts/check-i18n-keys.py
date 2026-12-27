#!/usr/bin/env python3
"""Validate Pawsh Fluent (.ftl) localization resources across crates/ and plugins/.

Checks performed across every `crates/*/locales/` and `plugins/*/locales/` directory:
1. Fluent `.ftl` syntax validation (valid headers, balanced `{}` placeables, closed string
   literals, valid select expressions with a `*` default variant, no empty message values).
2. Duplicate message ID detection within each `.ftl` file.
3. Exact `.ftl` file & message ID parity between `en` (source of truth) and every other locale.
4. Exact `$variable` placeholder parity between `en` and every translated message.

Supports `--allow-incomplete <lang>` to downgrade missing files/keys for work-in-progress
community locales to warnings while still failing on syntax errors, duplicate IDs, and
placeholder mismatches.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from dataclasses import dataclass, field
from pathlib import Path

IDENT_RE = re.compile(r"^[A-Za-z][A-Za-z0-9_-]*$")
TERM_RE = re.compile(r"^-[A-Za-z][A-Za-z0-9_-]*$")
ATTR_RE = re.compile(r"^\.[A-Za-z][A-Za-z0-9_-]*$")
VAR_NAME_RE = re.compile(r"^[A-Za-z][A-Za-z0-9_-]*$")


@dataclass(frozen=True)
class Diagnostic:
    level: str  # "error" or "warning"
    code: str
    path: str
    line: int
    message: str

    def format_line(self) -> str:
        loc = f"{self.path}:{self.line}" if self.line > 0 else self.path
        return f"[{self.level.upper()}] {self.code} ({loc}): {self.message}"


@dataclass
class FtlMessage:
    msg_id: str
    line: int
    variables: set[str] = field(default_factory=set)
    has_value: bool = False
    raw_pattern: str = ""


@dataclass
class ParsedFtl:
    path: str
    messages: dict[str, FtlMessage] = field(default_factory=dict)
    diagnostics: list[Diagnostic] = field(default_factory=list)


def _scan_placeable(
    text: str,
    start: int,
    path: str,
    base_line: int,
    variables: set[str],
    diagnostics: list[Diagnostic],
) -> int:
    """Scan a Fluent `{ ... }` placeable starting at `text[start] == '{'`.

    Returns the index immediately after the matching `}`, or `len(text)` on error.
    """
    n = len(text)
    assert text[start] == "{"
    i = start + 1
    in_string = False
    escaped = False
    is_select = False
    has_default_variant = False
    variant_count = 0
    # Track nesting inside select variant patterns
    select_started = False

    while i < n:
        ch = text[i]
        if in_string:
            if escaped:
                escaped = False
            elif ch == "\\":
                escaped = True
            elif ch == '"':
                in_string = False
            i += 1
            continue

        if ch == '"':
            in_string = True
            i += 1
            continue

        if ch == "{":
            # Nested placeable inside select variant pattern or nested expression
            i = _scan_placeable(text, i, path, base_line, variables, diagnostics)
            continue

        if ch == "}":
            if is_select:
                if variant_count == 0:
                    diagnostics.append(
                        Diagnostic(
                            level="error",
                            code="invalid-select",
                            path=path,
                            line=base_line,
                            message="Fluent select expression has no variants",
                        )
                    )
                elif not has_default_variant:
                    diagnostics.append(
                        Diagnostic(
                            level="error",
                            code="missing-default-variant",
                            path=path,
                            line=base_line,
                            message="Fluent select expression is missing a default `*[...]` variant",
                        )
                    )
            return i + 1

        if ch == "$" and i + 1 < n and text[i + 1].isalpha():
            j = i + 1
            while j < n and (text[j].isalnum() or text[j] in "_-"):
                j += 1
            var_name = text[i + 1 : j]
            if VAR_NAME_RE.match(var_name):
                variables.add(var_name)
            i = j
            continue

        if not select_started and text.startswith("->", i):
            is_select = True
            select_started = True
            i += 2
            continue

        if is_select and ch == "\n":
            # Check next non-space token for `[variant]` or `*[variant]`
            j = i + 1
            while j < n and text[j] in " \t":
                j += 1
            if j < n and text.startswith("*[", j):
                has_default_variant = True
                variant_count += 1
                close_b = text.find("]", j + 2)
                if close_b == -1 or "\n" in text[j + 2 : close_b]:
                    diagnostics.append(
                        Diagnostic(
                            level="error",
                            code="invalid-variant-key",
                            path=path,
                            line=base_line,
                            message="unclosed default select variant key `*[...`",
                        )
                    )
                    return n
                i = close_b + 1
                continue
            if j < n and text[j] == "[":
                variant_count += 1
                close_b = text.find("]", j + 1)
                if close_b == -1 or "\n" in text[j + 1 : close_b]:
                    diagnostics.append(
                        Diagnostic(
                            level="error",
                            code="invalid-variant-key",
                            path=path,
                            line=base_line,
                            message="unclosed select variant key `[...`",
                        )
                    )
                    return n
                i = close_b + 1
                continue

        i += 1

    if in_string:
        diagnostics.append(
            Diagnostic(
                level="error",
                code="unclosed-string",
                path=path,
                line=base_line,
                message="unclosed string literal inside Fluent placeable",
            )
        )
    else:
        diagnostics.append(
            Diagnostic(
                level="error",
                code="unclosed-brace",
                path=path,
                line=base_line,
                message="unclosed `{` placeable in Fluent pattern",
            )
        )
    return n


def _extract_pattern_variables(
    pattern_text: str,
    path: str,
    line_no: int,
    diagnostics: list[Diagnostic],
) -> set[str]:
    variables: set[str] = set()
    i = 0
    n = len(pattern_text)
    while i < n:
        ch = pattern_text[i]
        if ch == "{":
            i = _scan_placeable(pattern_text, i, path, line_no, variables, diagnostics)
            continue
        if ch == "}":
            diagnostics.append(
                Diagnostic(
                    level="error",
                    code="unmatched-brace",
                    path=path,
                    line=line_no,
                    message="unexpected unmatched `}` in Fluent pattern",
                )
            )
        i += 1
    return variables


def parse_ftl_text(text: str, path: str = "<memory>") -> ParsedFtl:
    """Parse a Fluent `.ftl` resource, extracting messages, `$var` placeholders, and errors."""
    result = ParsedFtl(path=path)
    lines = text.splitlines()
    idx = 0
    total = len(lines)

    while idx < total:
        raw_line = lines[idx]
        line_no = idx + 1
        stripped = raw_line.strip()

        if not stripped or raw_line.startswith("#"):
            idx += 1
            continue

        if raw_line[0] in (" ", "\t"):
            result.diagnostics.append(
                Diagnostic(
                    level="error",
                    code="unexpected-indent",
                    path=path,
                    line=line_no,
                    message=f"unexpected indented line outside message: `{stripped}`",
                )
            )
            idx += 1
            continue

        if "=" not in raw_line:
            result.diagnostics.append(
                Diagnostic(
                    level="error",
                    code="syntax-error",
                    path=path,
                    line=line_no,
                    message=f"expected `id = value` message entry, found `{stripped}`",
                )
            )
            idx += 1
            continue

        lhs, rhs = raw_line.split("=", 1)
        entry_id = lhs.strip()
        is_term = bool(TERM_RE.match(entry_id))
        is_msg = bool(IDENT_RE.match(entry_id))

        if not is_msg and not is_term:
            result.diagnostics.append(
                Diagnostic(
                    level="error",
                    code="invalid-identifier",
                    path=path,
                    line=line_no,
                    message=f"invalid Fluent identifier `{entry_id}`",
                )
            )
            idx += 1
            continue

        # Collect continuation lines (indented lines or blank lines followed by indented lines)
        value_lines: list[str] = []
        attr_lines: list[tuple[int, str]] = []
        first_rhs = rhs.lstrip(" \t")
        if first_rhs:
            value_lines.append(first_rhs)

        idx += 1
        in_attr = False
        while idx < total:
            nxt = lines[idx]
            if not nxt.strip():
                # Peek ahead: blank line continues multiline pattern only if followed by indented line
                look = idx + 1
                while look < total and not lines[look].strip():
                    look += 1
                if look < total and lines[look][0] in (" ", "\t"):
                    if not in_attr:
                        value_lines.append("")
                    idx += 1
                    continue
                break

            if nxt[0] in (" ", "\t"):
                trimmed_nxt = nxt.lstrip(" \t")
                if trimmed_nxt.startswith(".") and "=" in trimmed_nxt:
                    attr_name, attr_rhs = trimmed_nxt.split("=", 1)
                    if ATTR_RE.match(attr_name.strip()):
                        in_attr = True
                        attr_lines.append((idx + 1, attr_rhs.lstrip(" \t")))
                        idx += 1
                        continue
                if in_attr and attr_lines:
                    prev_ln, prev_val = attr_lines[-1]
                    attr_lines[-1] = (prev_ln, prev_val + "\n" + nxt)
                else:
                    value_lines.append(nxt)
                idx += 1
            else:
                break

        pattern_text = "\n".join(value_lines).strip()
        has_value = bool(pattern_text)

        if not has_value and not attr_lines:
            result.diagnostics.append(
                Diagnostic(
                    level="error",
                    code="empty-message",
                    path=path,
                    line=line_no,
                    message=f"Fluent entry `{entry_id}` has an empty value",
                )
            )
            continue

        if is_term:
            if has_value:
                _extract_pattern_variables(pattern_text, path, line_no, result.diagnostics)
            continue

        if entry_id in result.messages:
            prev = result.messages[entry_id]
            result.diagnostics.append(
                Diagnostic(
                    level="error",
                    code="duplicate-id",
                    path=path,
                    line=line_no,
                    message=f"duplicate Fluent message ID `{entry_id}` (previously defined at line {prev.line})",
                )
            )
            continue

        variables = _extract_pattern_variables(pattern_text, path, line_no, result.diagnostics)
        for attr_ln, attr_pat in attr_lines:
            variables |= _extract_pattern_variables(attr_pat, path, attr_ln, result.diagnostics)

        result.messages[entry_id] = FtlMessage(
            msg_id=entry_id,
            line=line_no,
            variables=variables,
            has_value=has_value,
            raw_pattern=pattern_text,
        )

    return result


@dataclass
class CheckSummary:
    locale_roots_scanned: int = 0
    ftl_files_checked: int = 0
    en_messages_total: int = 0
    locales_seen: set[str] = field(default_factory=set)
    diagnostics: list[Diagnostic] = field(default_factory=list)

    @property
    def errors(self) -> list[Diagnostic]:
        return [d for d in self.diagnostics if d.level == "error"]

    @property
    def warnings(self) -> list[Diagnostic]:
        return [d for d in self.diagnostics if d.level == "warning"]


def discover_locale_roots(repo_root: Path) -> list[Path]:
    """Find all `crates/*/locales` and `plugins/*/locales` directories."""
    roots: list[Path] = []
    for parent_name in ("crates", "plugins"):
        parent = repo_root / parent_name
        if not parent.is_dir():
            continue
        for child in sorted(parent.iterdir()):
            loc_dir = child / "locales"
            if loc_dir.is_dir():
                roots.append(loc_dir)
    return roots


def check_locale_root(
    locales_dir: Path,
    repo_root: Path,
    allow_incomplete: set[str],
    summary: CheckSummary,
) -> None:
    summary.locale_roots_scanned += 1
    rel_root = str(locales_dir.relative_to(repo_root))

    lang_dirs = sorted(
        p for p in locales_dir.iterdir() if p.is_dir() and not p.name.startswith(".")
    )
    en_dir = locales_dir / "en"
    if not en_dir.is_dir():
        summary.diagnostics.append(
            Diagnostic(
                level="error",
                code="missing-en-baseline",
                path=rel_root,
                line=0,
                message="locales directory is missing required baseline `en/` folder",
            )
        )
        return

    en_files = sorted(en_dir.glob("*.ftl"))
    if not en_files:
        summary.diagnostics.append(
            Diagnostic(
                level="error",
                code="empty-en-baseline",
                path=str(en_dir.relative_to(repo_root)),
                line=0,
                message="baseline `en/` folder contains no `.ftl` files",
            )
        )
        return

    summary.locales_seen.add("en")
    en_parsed: dict[str, ParsedFtl] = {}
    for ftl_path in en_files:
        rel_path = str(ftl_path.relative_to(repo_root))
        parsed = parse_ftl_text(ftl_path.read_text(encoding="utf-8"), path=rel_path)
        summary.ftl_files_checked += 1
        summary.en_messages_total += len(parsed.messages)
        summary.diagnostics.extend(parsed.diagnostics)
        en_parsed[ftl_path.name] = parsed

    for lang_dir in lang_dirs:
        lang = lang_dir.name
        if lang == "en":
            continue
        summary.locales_seen.add(lang)
        incomplete_level = "warning" if lang in allow_incomplete else "error"

        lang_files = {p.name: p for p in sorted(lang_dir.glob("*.ftl"))}

        for fname, en_data in en_parsed.items():
            if fname not in lang_files:
                summary.diagnostics.append(
                    Diagnostic(
                        level=incomplete_level,
                        code="missing-ftl-file",
                        path=str((lang_dir / fname).relative_to(repo_root)),
                        line=0,
                        message=f"locale `{lang}` is missing `{fname}` present in `en/`",
                    )
                )
                continue

            target_path = lang_files[fname]
            rel_target = str(target_path.relative_to(repo_root))
            target_data = parse_ftl_text(target_path.read_text(encoding="utf-8"), path=rel_target)
            summary.ftl_files_checked += 1
            summary.diagnostics.extend(target_data.diagnostics)

            for msg_id, en_msg in en_data.messages.items():
                target_msg = target_data.messages.get(msg_id)
                if target_msg is None:
                    summary.diagnostics.append(
                        Diagnostic(
                            level=incomplete_level,
                            code="missing-key",
                            path=rel_target,
                            line=0,
                            message=f"missing key `{msg_id}` (defined in `{en_data.path}:{en_msg.line}`)",
                        )
                    )
                    continue

                if target_msg.variables != en_msg.variables:
                    en_vars = sorted(en_msg.variables)
                    tgt_vars = sorted(target_msg.variables)
                    summary.diagnostics.append(
                        Diagnostic(
                            level="error",
                            code="placeholder-mismatch",
                            path=rel_target,
                            line=target_msg.line,
                            message=(
                                f"placeholder mismatch for `{msg_id}`: "
                                f"`en` uses {en_vars}, `{lang}` uses {tgt_vars}"
                            ),
                        )
                    )

            for extra_id, extra_msg in target_data.messages.items():
                if extra_id not in en_data.messages:
                    summary.diagnostics.append(
                        Diagnostic(
                            level="error",
                            code="extra-key",
                            path=rel_target,
                            line=extra_msg.line,
                            message=f"extra key `{extra_id}` in `{lang}` does not exist in `{en_data.path}`",
                        )
                    )

        for extra_fname, extra_path in lang_files.items():
            if extra_fname not in en_parsed:
                summary.diagnostics.append(
                    Diagnostic(
                        level="error",
                        code="extra-ftl-file",
                        path=str(extra_path.relative_to(repo_root)),
                        line=0,
                        message=f"extra `.ftl` file `{extra_fname}` in `{lang}` has no `en/` counterpart",
                    )
                )


def check_workspace(repo_root: Path, allow_incomplete: set[str] | None = None) -> CheckSummary:
    summary = CheckSummary()
    allowed = allow_incomplete or set()
    roots = discover_locale_roots(repo_root)
    if not roots:
        summary.diagnostics.append(
            Diagnostic(
                level="error",
                code="no-locale-roots",
                path=str(repo_root),
                line=0,
                message="no `crates/*/locales` or `plugins/*/locales` directories found",
            )
        )
        return summary

    for locales_dir in roots:
        check_locale_root(locales_dir, repo_root, allowed, summary)
    return summary


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Verify Fluent (.ftl) i18n keys, placeholders, and syntax across Pawsh."
    )
    parser.add_argument(
        "--root",
        type=Path,
        default=Path(__file__).resolve().parent.parent,
        help="Repository root directory (default: parent of scripts/).",
    )
    parser.add_argument(
        "--allow-incomplete",
        action="append",
        default=[],
        help="Locale tag(s) allowed to have missing keys/files (reported as warnings). "
        "May be passed multiple times or comma-separated (e.g. `--allow-incomplete ja,ko`).",
    )
    parser.add_argument(
        "--json-out",
        type=Path,
        default=None,
        help="Optional path to write a machine-readable JSON validation report.",
    )
    args = parser.parse_args(argv)

    allow_incomplete: set[str] = set()
    for item in args.allow_incomplete:
        for part in item.split(","):
            cleaned = part.strip()
            if cleaned:
                allow_incomplete.add(cleaned)

    summary = check_workspace(args.root.resolve(), allow_incomplete=allow_incomplete)

    for diag in summary.diagnostics:
        stream = sys.stderr if diag.level == "error" else sys.stdout
        print(diag.format_line(), file=stream)

    locales_sorted = sorted(summary.locales_seen)
    print(
        f"i18n check: {summary.locale_roots_scanned} locale roots, "
        f"{summary.ftl_files_checked} .ftl files, "
        f"{summary.en_messages_total} English keys, "
        f"locales={locales_sorted}, "
        f"{len(summary.errors)} errors, {len(summary.warnings)} warnings."
    )

    if args.json_out is not None:
        payload = {
            "locale_roots_scanned": summary.locale_roots_scanned,
            "ftl_files_checked": summary.ftl_files_checked,
            "en_messages_total": summary.en_messages_total,
            "locales": locales_sorted,
            "error_count": len(summary.errors),
            "warning_count": len(summary.warnings),
            "diagnostics": [
                {
                    "level": d.level,
                    "code": d.code,
                    "path": d.path,
                    "line": d.line,
                    "message": d.message,
                }
                for d in summary.diagnostics
            ],
        }
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        args.json_out.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")

    return 1 if summary.errors else 0


if __name__ == "__main__":
    raise SystemExit(main())
