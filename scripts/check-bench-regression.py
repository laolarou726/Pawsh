#!/usr/bin/env python3
"""Compare Criterion JSON benchmark estimates and flag performance regressions.

Supports two layouts:
  1. Single Criterion directory with named baselines (`--criterion-dir target/criterion
     --baseline main --candidate pr`): compares `<bench>/<baseline>/estimates.json`
     against `<bench>/<candidate>/estimates.json`.
  2. Separate baseline and candidate Criterion directories (`--baseline-dir bench-baseline
     --candidate-dir target/criterion`): compares `<baseline-dir>/<bench>/<baseline-name>/estimates.json`
     against `<candidate-dir>/<bench>/<candidate-name>/estimates.json` (defaulting to `new`).

Exits 0 when no benchmark regresses beyond `--threshold` percent (default 10.0%),
or exits 1 when one or more regressions exceed the threshold.
"""

from __future__ import annotations

import argparse
import json
import math
import sys
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Iterable


@dataclass(frozen=True)
class BenchComparison:
    name: str
    baseline_ns: float
    candidate_ns: float
    change_pct: float
    regressed: bool
    below_noise_floor: bool


@dataclass(frozen=True)
class RegressionReport:
    metric: str
    threshold_pct: float
    min_baseline_ns: float
    comparisons: list[BenchComparison]
    missing_in_baseline: list[str]
    missing_in_candidate: list[str]
    regressions: list[BenchComparison]


def read_estimate_ns(estimates_path: Path, metric: str) -> float:
    """Read a Criterion `estimates.json` metric (`median` or `mean`) in nanoseconds."""
    raw = json.loads(estimates_path.read_text(encoding="utf-8"))
    if metric not in raw or not isinstance(raw[metric], dict):
        raise ValueError(f"Metric '{metric}' missing in {estimates_path}")
    point = raw[metric].get("point_estimate")
    if not isinstance(point, (int, float)) or not math.isfinite(float(point)):
        raise ValueError(f"Non-finite '{metric}.point_estimate' in {estimates_path}")
    return float(point)


def collect_estimates(root: Path, run_name: str, metric: str) -> dict[str, float]:
    """Walk a Criterion output tree and return `{bench_id: ns}` for `run_name`."""
    if not root.exists():
        return {}
    results: dict[str, float] = {}
    for est_path in sorted(root.rglob("estimates.json")):
        if est_path.parent.name != run_name:
            continue
        bench_dir = est_path.parent.parent
        try:
            rel = bench_dir.relative_to(root)
        except ValueError:
            continue
        bench_id = rel.as_posix()
        if not bench_id or bench_id == ".":
            continue
        results[bench_id] = read_estimate_ns(est_path, metric)
    return results


def compare_estimates(
    baseline: dict[str, float],
    candidate: dict[str, float],
    *,
    metric: str = "median",
    threshold_pct: float = 10.0,
    min_baseline_ns: float = 0.0,
) -> RegressionReport:
    """Compare baseline and candidate benchmark timings and flag regressions."""
    all_baseline = set(baseline.keys())
    all_candidate = set(candidate.keys())
    shared = sorted(all_baseline & all_candidate)
    missing_in_baseline = sorted(all_candidate - all_baseline)
    missing_in_candidate = sorted(all_baseline - all_candidate)

    comparisons: list[BenchComparison] = []
    regressions: list[BenchComparison] = []

    for name in shared:
        base_ns = baseline[name]
        cand_ns = candidate[name]
        if base_ns <= 0.0:
            change_pct = 0.0 if cand_ns <= 0.0 else float("inf")
        else:
            change_pct = ((cand_ns - base_ns) / base_ns) * 100.0
        below_noise_floor = base_ns < min_baseline_ns
        regressed = (not below_noise_floor) and (change_pct > threshold_pct)
        item = BenchComparison(
            name=name,
            baseline_ns=base_ns,
            candidate_ns=cand_ns,
            change_pct=change_pct,
            regressed=regressed,
            below_noise_floor=below_noise_floor,
        )
        comparisons.append(item)
        if regressed:
            regressions.append(item)

    return RegressionReport(
        metric=metric,
        threshold_pct=threshold_pct,
        min_baseline_ns=min_baseline_ns,
        comparisons=comparisons,
        missing_in_baseline=missing_in_baseline,
        missing_in_candidate=missing_in_candidate,
        regressions=regressions,
    )


def format_duration_ns(ns: float) -> str:
    if ns >= 1_000_000_000.0:
        return f"{ns / 1_000_000_000.0:.3f} s"
    if ns >= 1_000_000.0:
        return f"{ns / 1_000_000.0:.3f} ms"
    if ns >= 1_000.0:
        return f"{ns / 1_000.0:.3f} us"
    return f"{ns:.2f} ns"


def render_markdown(report: RegressionReport) -> str:
    lines: list[str] = [
        "### Benchmark Regression Check",
        "",
        f"- Metric: `{report.metric}`",
        f"- Regression threshold: `+{report.threshold_pct:.1f}%`",
        f"- Benchmarks compared: `{len(report.comparisons)}`",
        f"- Regressions detected: `{len(report.regressions)}`",
        "",
    ]

    if report.comparisons:
        lines.extend(
            [
                "| Benchmark | Baseline | Candidate | Change | Status |",
                "| :--- | ---: | ---: | ---: | :--- |",
            ]
        )
        for item in report.comparisons:
            if math.isinf(item.change_pct):
                delta_str = "+inf%"
            else:
                delta_str = f"{item.change_pct:+.2f}%"
            if item.regressed:
                status = "REGRESSION"
            elif item.below_noise_floor:
                status = "below-noise-floor"
            elif item.change_pct <= -report.threshold_pct:
                status = "improved"
            else:
                status = "ok"
            lines.append(
                f"| `{item.name}` | {format_duration_ns(item.baseline_ns)} | "
                f"{format_duration_ns(item.candidate_ns)} | {delta_str} | {status} |"
            )
    else:
        lines.append("_No overlapping benchmarks found between baseline and candidate._")

    if report.missing_in_baseline:
        lines.extend(
            [
                "",
                "New benchmarks without baseline: "
                + ", ".join(f"`{name}`" for name in report.missing_in_baseline),
            ]
        )
    if report.missing_in_candidate:
        lines.extend(
            [
                "",
                "Baseline benchmarks missing in candidate: "
                + ", ".join(f"`{name}`" for name in report.missing_in_candidate),
            ]
        )

    return "\n".join(lines) + "\n"


def report_to_json(report: RegressionReport) -> dict[str, object]:
    return {
        "metric": report.metric,
        "threshold_pct": report.threshold_pct,
        "min_baseline_ns": report.min_baseline_ns,
        "compared_count": len(report.comparisons),
        "regression_count": len(report.regressions),
        "passed": len(report.regressions) == 0,
        "comparisons": [asdict(c) for c in report.comparisons],
        "regressions": [asdict(c) for c in report.regressions],
        "missing_in_baseline": report.missing_in_baseline,
        "missing_in_candidate": report.missing_in_candidate,
    }


def parse_args(argv: Iterable[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Compare Criterion estimates.json runs and fail on >threshold% regressions."
    )
    parser.add_argument(
        "--criterion-dir",
        type=Path,
        default=None,
        help="Single Criterion directory containing both --baseline-name and --candidate-name.",
    )
    parser.add_argument(
        "--baseline-dir",
        type=Path,
        default=None,
        help="Criterion directory holding baseline estimates.",
    )
    parser.add_argument(
        "--candidate-dir",
        type=Path,
        default=None,
        help="Criterion directory holding candidate estimates.",
    )
    parser.add_argument(
        "--baseline-name",
        default="base",
        help="Baseline subdirectory name inside each benchmark folder (default: base).",
    )
    parser.add_argument(
        "--candidate-name",
        default="new",
        help="Candidate subdirectory name inside each benchmark folder (default: new).",
    )
    parser.add_argument(
        "--metric",
        choices=("median", "mean"),
        default="median",
        help="Criterion estimate field to compare (default: median).",
    )
    parser.add_argument(
        "--threshold",
        type=float,
        default=10.0,
        help="Maximum allowed regression percentage before failing (default: 10.0).",
    )
    parser.add_argument(
        "--min-baseline-ns",
        type=float,
        default=0.0,
        help="Ignore regressions on sub-noise benchmarks faster than this baseline duration in ns.",
    )
    parser.add_argument(
        "--allow-missing-baseline",
        action="store_true",
        help="Exit 0 with a notice when no baseline estimates exist yet (bootstrap on first CI run).",
    )
    parser.add_argument(
        "--markdown-out",
        type=Path,
        default=None,
        help="Optional path to write a Markdown summary table.",
    )
    parser.add_argument(
        "--json-out",
        type=Path,
        default=None,
        help="Optional path to write a machine-readable JSON report.",
    )
    return parser.parse_args(list(argv) if argv is not None else None)


def main(argv: Iterable[str] | None = None) -> int:
    args = parse_args(argv)
    if args.criterion_dir is not None:
        base_dir = args.criterion_dir
        cand_dir = args.criterion_dir
    else:
        if args.baseline_dir is None or args.candidate_dir is None:
            print(
                "error: specify either --criterion-dir or both --baseline-dir and --candidate-dir",
                file=sys.stderr,
            )
            return 2
        base_dir = args.baseline_dir
        cand_dir = args.candidate_dir

    baseline = collect_estimates(base_dir, args.baseline_name, args.metric)
    candidate = collect_estimates(cand_dir, args.candidate_name, args.metric)

    if not candidate:
        print(
            f"error: no candidate estimates found in '{cand_dir}' for run '{args.candidate_name}'",
            file=sys.stderr,
        )
        return 2

    if not baseline:
        if args.allow_missing_baseline:
            notice = (
                "### Benchmark Regression Check\n\n"
                "_No baseline estimates available yet; skipping regression gate for bootstrap run._\n"
            )
            if args.markdown_out is not None:
                args.markdown_out.write_text(notice, encoding="utf-8")
            if args.json_out is not None:
                args.json_out.write_text(
                    json.dumps(
                        {
                            "passed": True,
                            "bootstrapped": True,
                            "candidate_count": len(candidate),
                        },
                        indent=2,
                    )
                    + "\n",
                    encoding="utf-8",
                )
            print(notice)
            return 0
        print(
            f"error: no baseline estimates found in '{base_dir}' for run '{args.baseline_name}'",
            file=sys.stderr,
        )
        return 2

    report = compare_estimates(
        baseline,
        candidate,
        metric=args.metric,
        threshold_pct=args.threshold,
        min_baseline_ns=args.min_baseline_ns,
    )
    md = render_markdown(report)
    if args.markdown_out is not None:
        args.markdown_out.write_text(md, encoding="utf-8")
    if args.json_out is not None:
        args.json_out.write_text(
            json.dumps(report_to_json(report), indent=2) + "\n", encoding="utf-8"
        )

    print(md)
    if report.regressions:
        for reg in report.regressions:
            print(
                f"REGRESSION: {reg.name} regressed by {reg.change_pct:+.2f}% "
                f"({format_duration_ns(reg.baseline_ns)} -> {format_duration_ns(reg.candidate_ns)}, "
                f"limit +{report.threshold_pct:.1f}%)",
                file=sys.stderr,
            )
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
