"""Unit tests for scripts/check-bench-regression.py."""

from __future__ import annotations

import importlib.util
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
BENCH_SCRIPT = REPO_ROOT / "scripts" / "check-bench-regression.py"


def _load_module(name: str, path: Path):
    spec = importlib.util.spec_from_file_location(name, path)
    assert spec and spec.loader
    mod = importlib.util.module_from_spec(spec)
    sys.modules[name] = mod
    spec.loader.exec_module(mod)
    return mod


bench_mod = _load_module("check_bench_regression", BENCH_SCRIPT)


def _write_estimate(root: Path, bench_id: str, run_name: str, median_ns: float, mean_ns: float | None = None) -> None:
    target = root / bench_id / run_name
    target.mkdir(parents=True, exist_ok=True)
    payload = {
        "median": {
            "point_estimate": median_ns,
            "standard_error": median_ns * 0.01,
        },
        "mean": {
            "point_estimate": mean_ns if mean_ns is not None else median_ns * 1.02,
            "standard_error": median_ns * 0.01,
        },
    }
    (target / "estimates.json").write_text(json.dumps(payload), encoding="utf-8")


class BenchRegressionTests(unittest.TestCase):
    def test_compare_within_threshold_passes(self) -> None:
        report = bench_mod.compare_estimates(
            baseline={
                "vt_parse_throughput/mixed_sgr/512k": 1_000_000.0,
                "osc133_scan/semantic_blocks/400": 500_000.0,
                "ssh_config_parse/parse_str/250_hosts": 2_000_000.0,
            },
            candidate={
                "vt_parse_throughput/mixed_sgr/512k": 1_099_000.0,  # +9.9% (ok)
                "osc133_scan/semantic_blocks/400": 420_000.0,       # -16% (improved)
                "ssh_config_parse/parse_str/250_hosts": 2_000_000.0,
            },
            threshold_pct=10.0,
        )
        self.assertEqual(len(report.comparisons), 3)
        self.assertEqual(report.regressions, [])
        md = bench_mod.render_markdown(report)
        self.assertIn("improved", md)
        self.assertNotIn("REGRESSION", md)

    def test_compare_flags_regression_over_threshold(self) -> None:
        report = bench_mod.compare_estimates(
            baseline={
                "search_soft_wrap/literal_cross_wrap": 1_000_000.0,
                "zmodem_crc_escape/crc32_ieee_16k": 100_000.0,
            },
            candidate={
                "search_soft_wrap/literal_cross_wrap": 1_150_000.0,  # +15.0%
                "zmodem_crc_escape/crc32_ieee_16k": 105_000.0,       # +5.0%
            },
            threshold_pct=10.0,
        )
        self.assertEqual(len(report.regressions), 1)
        self.assertEqual(report.regressions[0].name, "search_soft_wrap/literal_cross_wrap")
        self.assertAlmostEqual(report.regressions[0].change_pct, 15.0, places=4)

    def test_min_baseline_ns_filters_sub_noise_regressions(self) -> None:
        report = bench_mod.compare_estimates(
            baseline={"tiny_microbench": 50.0, "real_hotpath": 50_000.0},
            candidate={"tiny_microbench": 80.0, "real_hotpath": 52_000.0},
            threshold_pct=10.0,
            min_baseline_ns=200.0,
        )
        self.assertEqual(report.regressions, [])
        by_name = {c.name: c for c in report.comparisons}
        self.assertTrue(by_name["tiny_microbench"].below_noise_floor)
        self.assertFalse(by_name["tiny_microbench"].regressed)

    def test_single_criterion_dir_cli_flags_regression_and_writes_reports(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            crit = Path(tmp) / "criterion"
            _write_estimate(crit, "vt_parse_throughput/mixed_sgr/512k", "main", 2_000_000.0)
            _write_estimate(crit, "vt_parse_throughput/mixed_sgr/512k", "pr", 2_300_000.0)
            _write_estimate(crit, "osc133_scan/semantic_blocks/400", "main", 800_000.0)
            _write_estimate(crit, "osc133_scan/semantic_blocks/400", "pr", 810_000.0)

            md_out = Path(tmp) / "report.md"
            json_out = Path(tmp) / "report.json"

            proc = subprocess.run(
                [
                    sys.executable,
                    str(BENCH_SCRIPT),
                    "--criterion-dir",
                    str(crit),
                    "--baseline-name",
                    "main",
                    "--candidate-name",
                    "pr",
                    "--threshold",
                    "10.0",
                    "--markdown-out",
                    str(md_out),
                    "--json-out",
                    str(json_out),
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 1)
            self.assertIn("REGRESSION: vt_parse_throughput/mixed_sgr/512k", proc.stderr)
            doc = json.loads(json_out.read_text(encoding="utf-8"))
            self.assertFalse(doc["passed"])
            self.assertEqual(doc["regression_count"], 1)
            self.assertEqual(doc["compared_count"], 2)
            md_text = md_out.read_text(encoding="utf-8")
            self.assertIn("REGRESSION", md_text)
            self.assertIn("vt_parse_throughput/mixed_sgr/512k", md_text)

    def test_dual_directories_cli_pass_and_missing_baseline_bootstrap(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            base_dir = Path(tmp) / "base"
            cand_dir = Path(tmp) / "cand"
            _write_estimate(cand_dir, "ssh_config_parse/parse_str/250_hosts", "pr", 1_500_000.0)

            # Bootstrap mode succeeds cleanly when baseline directory is empty
            md_boot = Path(tmp) / "boot.md"
            json_boot = Path(tmp) / "boot.json"
            proc_boot = subprocess.run(
                [
                    sys.executable,
                    str(BENCH_SCRIPT),
                    "--baseline-dir",
                    str(base_dir),
                    "--candidate-dir",
                    str(cand_dir),
                    "--baseline-name",
                    "main",
                    "--candidate-name",
                    "pr",
                    "--allow-missing-baseline",
                    "--markdown-out",
                    str(md_boot),
                    "--json-out",
                    str(json_boot),
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc_boot.returncode, 0, proc_boot.stderr)
            self.assertTrue(json.loads(json_boot.read_text(encoding="utf-8"))["bootstrapped"])

            # Once baseline exists and candidate improves, exit code is 0
            _write_estimate(base_dir, "ssh_config_parse/parse_str/250_hosts", "main", 1_600_000.0)
            proc_ok = subprocess.run(
                [
                    sys.executable,
                    str(BENCH_SCRIPT),
                    "--baseline-dir",
                    str(base_dir),
                    "--candidate-dir",
                    str(cand_dir),
                    "--baseline-name",
                    "main",
                    "--candidate-name",
                    "pr",
                    "--threshold",
                    "10.0",
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc_ok.returncode, 0, proc_ok.stderr)

    def test_missing_metric_raises_value_error(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp) / "estimates.json"
            p.write_text(json.dumps({"mean": {"point_estimate": 123.0}}), encoding="utf-8")
            with self.assertRaises(ValueError):
                bench_mod.read_estimate_ns(p, "median")

    def test_duration_formatter_scales_units(self) -> None:
        self.assertEqual(bench_mod.format_duration_ns(42.5), "42.50 ns")
        self.assertEqual(bench_mod.format_duration_ns(12_500.0), "12.500 us")
        self.assertEqual(bench_mod.format_duration_ns(3_250_000.0), "3.250 ms")
        self.assertEqual(bench_mod.format_duration_ns(2_500_000_000.0), "2.500 s")


if __name__ == "__main__":
    unittest.main()
