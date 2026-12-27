#!/usr/bin/env python3
"""Unit tests for `scripts/check-i18n-keys.py`."""

from __future__ import annotations

import importlib.util
import tempfile
import unittest
from pathlib import Path

SCRIPT_PATH = Path(__file__).resolve().parent.parent / "check-i18n-keys.py"
SPEC = importlib.util.spec_from_file_location("check_i18n_keys", SCRIPT_PATH)
assert SPEC is not None and SPEC.loader is not None
MOD = importlib.util.module_from_spec(SPEC)
import sys
sys.modules[SPEC.name] = MOD
SPEC.loader.exec_module(MOD)


def _write(path: Path, content: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")


class CheckI18nKeysTests(unittest.TestCase):
    def test_valid_ftl_with_plurals_platform_and_escaped_braces(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _write(
                root / "crates/demo/locales/en/demo.ftl",
                """# Header comment
demo-title = Demo Title
demo-greeting = Hello, { $user }!
demo-count =
    { $count ->
        [0] Core Mode
        [one] { $count } plugin active
       *[other] { $count } plugins active
    }
demo-snippet = Supports { "{{" }var{ "}}" } placeholders
demo-platform =
    { PLATFORM() ->
        [macos] ⌘+Click to open
       *[other] Ctrl+Click to open
    }
""",
            )
            _write(
                root / "crates/demo/locales/zh-CN/demo.ftl",
                """# 中文注释
demo-title = 示例标题
demo-greeting = 你好，{ $user }！
demo-count =
    { $count ->
        [0] 纯核心模式
       *[other] 已启用 { $count } 个插件
    }
demo-snippet = 支持 { "{{" }var{ "}}" } 占位符
demo-platform =
    { PLATFORM() ->
        [macos] 按住 ⌘ 点击打开
       *[other] 按住 Ctrl 点击打开
    }
""",
            )

            summary = MOD.check_workspace(root)
            self.assertEqual(summary.errors, [])
            self.assertEqual(summary.warnings, [])
            self.assertEqual(summary.en_messages_total, 5)
            self.assertEqual(summary.ftl_files_checked, 2)
            self.assertEqual(MOD.main(["--root", str(root)]), 0)

    def test_detects_missing_key_and_missing_file(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _write(
                root / "plugins/demo/locales/en/demo.ftl",
                "demo-a = Alpha\ndemo-b = Beta\n",
            )
            _write(
                root / "plugins/demo/locales/en/cmd.ftl",
                "cmd-demo-open = Open Demo\n",
            )
            _write(
                root / "plugins/demo/locales/zh-CN/demo.ftl",
                "demo-a = 甲\n",
            )

            summary = MOD.check_workspace(root)
            codes = {d.code for d in summary.errors}
            self.assertIn("missing-key", codes)
            self.assertIn("missing-ftl-file", codes)
            self.assertEqual(MOD.main(["--root", str(root)]), 1)

            # `--allow-incomplete` downgrades missing keys/files to warnings only
            wip_summary = MOD.check_workspace(root, allow_incomplete={"zh-CN"})
            self.assertEqual(wip_summary.errors, [])
            warn_codes = {d.code for d in wip_summary.warnings}
            self.assertIn("missing-key", warn_codes)
            self.assertIn("missing-ftl-file", warn_codes)
            self.assertEqual(
                MOD.main(["--root", str(root), "--allow-incomplete", "zh-CN"]), 0
            )

    def test_detects_placeholder_mismatch_even_with_allow_incomplete(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _write(
                root / "crates/demo/locales/en/demo.ftl",
                "demo-status = Reconnecting to { $host } (#{ $attempt })\n",
            )
            _write(
                root / "crates/demo/locales/zh-CN/demo.ftl",
                "demo-status = 正在重连 { $host } (#{ $attempts })\n",
            )

            summary = MOD.check_workspace(root, allow_incomplete={"zh-CN"})
            self.assertEqual(len(summary.errors), 1)
            self.assertEqual(summary.errors[0].code, "placeholder-mismatch")
            self.assertIn("attempts", summary.errors[0].message)

    def test_detects_duplicate_message_ids_and_syntax_errors(self) -> None:
        parsed_dup = MOD.parse_ftl_text(
            "demo-a = First\ndemo-a = Duplicate\n", path="dup.ftl"
        )
        self.assertEqual([d.code for d in parsed_dup.diagnostics], ["duplicate-id"])

        parsed_unclosed = MOD.parse_ftl_text(
            "demo-bad = Hello { $name\n", path="bad.ftl"
        )
        self.assertEqual([d.code for d in parsed_unclosed.diagnostics], ["unclosed-brace"])

        parsed_select = MOD.parse_ftl_text(
            "demo-sel =\n    { $n ->\n        [one] 1 item\n    }\n", path="sel.ftl"
        )
        self.assertEqual(
            [d.code for d in parsed_select.diagnostics], ["missing-default-variant"]
        )

    def test_detects_extra_orphaned_key(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _write(root / "crates/demo/locales/en/demo.ftl", "demo-a = Alpha\n")
            _write(
                root / "crates/demo/locales/zh-CN/demo.ftl",
                "demo-a = 甲\ndemo-orphan = 孤立键\n",
            )

            summary = MOD.check_workspace(root)
            self.assertEqual([d.code for d in summary.errors], ["extra-key"])


if __name__ == "__main__":
    unittest.main()
