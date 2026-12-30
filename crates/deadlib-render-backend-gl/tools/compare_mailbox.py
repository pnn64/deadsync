"""Compare OpenGL submission policies in the Windows release scene host."""
import argparse
import csv
from itertools import groupby, pairwise
import os
from pathlib import Path
from statistics import median
import subprocess
import sys

HERE = Path(__file__).resolve().parent
TARGET = HERE.parents[2] / "target"
HOST = TARGET / "release" / "gl-preview-scene-ab.exe"
SAMPLES = TARGET / "gl-preview-scene-ab" / "mailbox"
POLICIES = ["two", "one", "finish"]


def run(seconds):
    subprocess.run([sys.executable, HERE / "compare_native.py", "scene"], check=True)
    SAMPLES.mkdir(exist_ok=True)
    env = os.environ.copy()
    for key in ("DEADLIB_GL_SCENE_CORE", "DEADLIB_GL_SCENE_LEGACY_BASE"):
        env.pop(key, None)
    for i in range(3):
        # Each policy gets each position once.
        for policy in POLICIES[i:] + POLICIES[:i]:
            stem = SAMPLES / f"{i + 1}-{policy}"
            print(stem.name, flush=True)
            env["DEADLIB_GL_SCENE_SLOTS"] = "1" if policy == "one" else "2"
            mode = "finish" if policy == "finish" else "fence"
            result = subprocess.run(
                [HOST, "mailbox", mode, str(seconds), stem.with_suffix(".csv")],
                env=env, text=True, stdout=subprocess.PIPE, check=True,
            )
            stem.with_suffix(".log").write_text(result.stdout, encoding="utf-8")
            print(result.stdout, flush=True)


def quantiles(name, values):
    ordered = sorted(values)
    if not ordered:
        raise ValueError(f"No {name} samples")
    return {
        f"{name}_{label}_ms": f"{ordered[(len(ordered) * q - 1) // 1000] / 1e6:.4f}"
        for label, q in [("p50", 500), ("p95", 950), ("p99", 990),
                         ("p999", 999), ("max", 1000)]
    }


def summarize(path):
    with path.open(newline="") as stream:
        groups = groupby(csv.DictReader(stream), lambda row: (row["scene"], row["case"]))
        for (scene, case), rows in groups:
            data = list(rows)
            ok = [r for r in data if int(r["accepted"])]
            summary = dict(
                run=path.stem, scene=scene, case=case, accepted=len(ok), deferred=len(data) - len(ok)
            )
            if case != "probe":
                # Elapsed time includes any post-swap finish. Timestamp gaps
                # span the preceding frame's finish and any deferred attempts.
                returns = [int(r["return_ns"]) for r in ok]
                gaps = [b - a for a, b in pairwise(returns)]
                summary.update(
                    fps=round(len(ok) * 1e9 / int(data[-1]["end_ns"]), 2),
                    missed_ticks=sum(int(r["missed"]) for r in data),
                    gaps_over_240hz_period=sum(g * 240 > 1e9 for g in gaps),
                    gaps_over_1_5_periods="",
                )
                if case != "uncapped":
                    summary["gaps_over_1_5_periods"] = sum(g * int(case) > 1.5e9 for g in gaps)
                summary.update(quantiles("gap", gaps))
            summary.update(quantiles("work", (int(r["end_ns"]) - int(r["start_ns"]) for r in ok)))
            summary.update(quantiles("wait", (int(r["wait_ns"]) for r in ok)))
            summary.update(quantiles("swap", (int(r["swap_ns"]) for r in ok)))
            summary.update(quantiles("finish", (int(r["end_ns"]) - int(r["return_ns"]) for r in ok)))
            yield summary


def report():
    rows = []
    captures = None
    for i in range(1, 4):
        for policy in POLICIES:
            path = SAMPLES / f"{i}-{policy}.csv"
            log = path.with_suffix(".log").read_text(encoding="utf-8").splitlines()
            hashes = [s for s in log if s.startswith("capture ")]
            if len(hashes) != 2 or (captures is not None and hashes != captures):
                raise RuntimeError(f"Capture mismatch in {path.stem}")
            captures = hashes
            cases = list(summarize(path))
            expected = {(s, c) for s in ("static", "mixed") for c in ("uncapped", "480", "240", "probe")}
            if {(r["scene"], r["case"]) for r in cases} != expected:
                raise RuntimeError(f"Incomplete run {path.stem}")
            rows.extend(cases)
    output = SAMPLES / "summary.csv"
    with output.open("w", newline="") as stream:
        keys = dict.fromkeys(k for row in rows for k in row)
        writer = csv.DictWriter(stream, fieldnames=keys, lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)
    print(output)
    print("Medians across runs (ms). Missed ticks are totals.")
    print("Scene   Case      Policy      FPS   Gap50   Gap99  Work50  Wait50  Swap50  Finish50  Missed")
    for scene, case in dict.fromkeys((r["scene"], r["case"]) for r in rows):
        for policy in POLICIES:
            group = [r for r in rows if r["scene"] == scene and r["case"] == case
                     and r["run"].endswith("-" + policy)]
            fields = ["fps", "gap_p50_ms", "gap_p99_ms", "work_p50_ms", "wait_p50_ms",
                      "swap_p50_ms", "finish_p50_ms"]
            values = [f"{median(float(r[k]) for r in group):7.3f}" if k in group[0] else "      -"
                      for k in fields]
            missed = sum(r.get("missed_ticks", 0) for r in group)
            print(f"{scene:7} {case:9} {policy:7}", *values, f"{missed:7}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seconds", type=int, default=4, help="sample time per throughput case")
    parser.add_argument("--report-only", action="store_true", help="reuse existing raw CSVs")
    options = parser.parse_args()
    if not options.report_only:
        if options.seconds <= 0:
            parser.error("--seconds must be positive")
        run(options.seconds)
    report()
