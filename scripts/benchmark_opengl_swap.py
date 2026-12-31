"""Timing of the same OpenGL swap experiment with and without PresentMon."""
import argparse
from bisect import bisect_left, bisect_right
from itertools import pairwise
import json
import os
from pathlib import Path
import re

import benchmark_dense as dense
import benchmark_drift as drift


OUTPUT_FIELDS = """
windows_mode other_modes long_gaps display_gap_over_1ms audio_change_ms
method outputs age_ms error_p95_ms error_p999_ms over_1ms
over_2ms over_3ms long_steps_over_2ms long_with_present_over_2ms
""".split()


def stalls(frames, start, end, presents=None):
    """Time the next song sample independently of the placement of the GL waits."""
    samples = [f for f in frames if start * 1_000_000_000 <= f["music_ns"] < end * 1_000_000_000]
    if (len(samples) < 2 or any(f["flags"] & 32 for f in samples)
            or any(b["frame"] != a["frame"] + 1 for a, b in pairwise(samples))):
        raise ValueError("Need consecutive non-deferred draws")
    gaps = [b["audio_sample_host_ns"] - a["audio_sample_host_ns"] for a, b in pairwise(samples)]
    if samples[0]["audio_sample_host_ns"] <= 0 or min(gaps) <= 0:
        raise ValueError("Nonmonotonic song sample timestamps")
    swaps = [f["present_us"] * 1000 for f in samples]
    waits = [f["gpu_wait_us"] * 1000 for f in samples]
    result = {}
    for name, times in (("swap", swaps), ("wait", waits), ("gap", gaps)):
        q = drift.quantiles(name, times)
        for label in ("p50", "p999", "max"):
            key = f"{name}_{label}_ms"
            result[key] = q[key]
        for ms in (2, 3):
            result[f"{name}_over_{ms}ms"] = sum(t > ms * 1_000_000 for t in times)
    result["gap_and_swap_over_2ms"] = sum(
        gap > 2_000_000 and swap > 2_000_000 for gap, swap in zip(gaps, swaps))
    # These are host-clock deltas between successive stalls in this section.
    slow = [r["audio_sample_host_ns"] for r in samples if r["present_us"] > 2000]
    result["swap_pairs"] = max(0, len(slow) - 1)
    result["swap_pairs_1000_1100ms"] = sum(
        1_000_000_000 <= b - a < 1_100_000_000 for a, b in pairwise(slow))
    # Look for a pause in Windows present events during each slow swap.
    # This compares timestamps directly, with no event-to-draw assignment.
    result["swap_with_present_gap_over_2ms"] = ""
    if presents is not None:
        if any(b <= a for a, b in pairwise(presents)):
            raise ValueError("Nonmonotonic present events")
        count = 0
        for frame in samples:
            if frame["present_us"] <= 2000:
                continue
            last = frame["present_return_host_ns"]
            first = last - 1000 * frame["present_us"]
            left = bisect_right(presents, first)
            right = bisect_left(presents, last)
            if not left or right == len(presents):
                raise ValueError("Present trace does not bracket the slow swap")
            count += any(b - a > 2_000_000 for a, b in pairwise(presents[left - 1:right + 1]))
        result["swap_with_present_gap_over_2ms"] = count
    return result


def report(directory, game_only=False):
    log = (directory / "data/deadsync.log").read_text(encoding="utf-8")
    experiment = set(re.findall(r"GL experiment policy=([a-z,]+) slots=(\d+)", log))
    if len(experiment) != 1 or not re.search(r"Compiled gameplay lua for 'Dense pacing'.*overlays=48,", log):
        raise ValueError(f"{directory.name} requires one recorded policy and the dense fixture")
    policy, slots = experiment.pop()
    capture = None if game_only else drift.load_capture(directory)
    result, frames = capture[:2] if capture else drift.read_frames(directory)
    config, build, pacing = (result[k] for k in ("expected_runtime", "build", "pacing"))
    if (config["renderer"] != "OpenGL" or config["present_mode"] != "mailbox"
            or pacing["present_mode"] != "immediate"):
        raise ValueError(f"{directory.name} requires OpenGL Mailbox resolved to Immediate")
    if not frames or frames[0]["music_ns"] >= 2e9 or frames[-1]["music_ns"] < 22e9:
        raise ValueError(f"{directory.name} ended outside the measurement bounds")
    if game_only and (directory / "display.csv").exists():
        raise ValueError(f"{directory.name} has a PresentMon trace")
    display = {} if game_only else {r["start_s"]: r for r in dense.report(directory, capture=capture)}
    presents = [event[0] for event in capture[3]] if capture else None
    case = json.loads((directory / "case.json").read_bytes())
    if game_only and dense.digest(Path(case["simfile"])) != case["simfile_sha256"]:
        raise ValueError("Changed simfile")
    rows = []
    for section, start in (("effects", 2), ("static", 14)):
        end = start + 8
        selected = sum(start <= r["music_ns"] // 10**9 < end for r in frames)
        row = dict(case=directory.name, build_hash=build["hash"], exe_sha256=build["executable_sha256"],
                   experiment=policy, slots=slots, display_mode=config["display_mode"],
                   vsync=config["vsync"], max_fps=config["max_fps"], resolved_mode=pacing["present_mode"],
                   refresh_millihertz=config["display_refresh_millihertz"], presentmon=not game_only,
                   client_sampled=(directory / "client.json").is_file(),
                   simfile_sha256=case["simfile_sha256"], captured=len(frames),
                   section=section, start_s=start, end_s=end, draws=selected,
                   draws_per_s=round(selected / 8, 2), audio_underruns=pacing["audio_underruns"],
                   audio_clock_fallbacks=pacing["audio_clock_fallbacks"],
                   audio_sanity_failures=pacing["audio_sanity_failures"])
        row.update(stalls(frames, start, end, presents))
        if not game_only and row["gap_p999_ms"] != display[start]["sample_gap_p999_ms"]:
            raise ValueError("Inconsistent sample selection")
        row.update({key: display[start][key] if display else "" for key in OUTPUT_FIELDS})
        rows.append(row)
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("names", nargs="+", help="Case names under target/audio-present")
    parser.add_argument("--output", type=Path, default=drift.BASE / "opengl-swap.csv")
    parser.add_argument("--game-only", action="store_true", help="Measure the game without PresentMon")
    parser.add_argument("--exe", type=Path, help="Capture one case with the experiment build")
    parser.add_argument("--policy", default="control", help="Comma-separated experiment flags")
    parser.add_argument("--display", choices=("Windowed", "Borderless", "Exclusive"), default="Windowed")
    parser.add_argument("--frames", type=int, default=40000)
    parser.add_argument("--monitor", default=r"\\.\DISPLAY1")
    parser.add_argument("--refresh", type=int, default=240000)
    parser.add_argument("--presentmon", type=Path, default=drift.ROOT / "target/PresentMon-2.6.1-x64.exe")
    args = parser.parse_args()
    if any(not re.fullmatch(r"[a-zA-Z0-9_-]+", n) for n in args.names):
        parser.error("Use case names containing letters, digits, underscores or dashes")
    if args.exe:
        if len(args.names) != 1:
            parser.error("Capture requires one fresh name")
        if args.game_only:
            args.presentmon = None
        elif not args.presentmon.is_file():
            parser.error("Capture requires PresentMon or --game-only")
        args.renderer = "OpenGL"
        os.environ["DEADSYNC_GL_TEST"] = args.policy
        dense.capture(args)
    rows = [r for n in args.names for r in report(drift.BASE / n, args.game_only)]
    if args.exe and rows[0]["experiment"] != args.policy:
        raise ValueError("Unexpected GL experiment policy")
    drift.write_csv(args.output, rows)


if __name__ == "__main__":
    main()
