"""Join per-process DxgKrnl events to timed Windows OpenGL swaps, VSync off."""
import argparse
from bisect import bisect_left, bisect_right
import csv
from itertools import pairwise
from pathlib import Path
import re
from statistics import median
import subprocess

import benchmark_dense as dense
import benchmark_drift as drift
import benchmark_opengl_schedule as schedule


def records(path):
    with path.open(newline="") as stream:
        return [{k: int(v) for k, v in r.items()} for r in csv.DictReader(stream)]


def timeline(events, count, *, require_worker=True):
    """Validate the observed WGL path before using per-event ordinals."""
    if count < 3 or len(events) != 5 * count:
        raise ValueError("Incomplete graphics trace")
    if len({r["window_tid"] for r in events}) != 1 or len({r["tid"] for r in events}) != 1:
        raise ValueError("Expected one window thread and one presentation thread")
    if require_worker and events[0]["tid"] == events[0]["window_tid"]:
        raise ValueError("This test requires a separate presentation thread")
    if any(b["qpc"] < a["qpc"] for a, b in pairwise(events)):
        raise ValueError("Events out of order")
    ids = [r["id"] for r in events]
    # The first present has no previous object to retire. The last two
    # semaphore stop events follow the final present during shutdown.
    if ids != [88, 230, 166, 184] + [88, 230, 166, 184, 90] * (count - 1) + [90]:
        raise ValueError("Unexpected graphics event order")
    starts = [r["object"] for r in events if r["id"] == 88]
    stops = [r["object"] for r in events if r["id"] == 90]
    # Teardown can close the final two objects in either order.
    if (starts != list(range(1, count + 1)) or stops[:-2] != starts[:-2]
            or sorted(stops[-2:]) != starts[-2:]):
        raise ValueError("Semaphore lifetime mismatch")
    presents = [r["qpc"] for r in events if r["id"] == 184]
    retired = [r["qpc"] for r in events if r["id"] == 90]
    return presents, retired


def flat_ticks(samples, left, right):
    """Lower bound on spacing between equal readings entirely inside the interval."""
    longest = 0
    first = None
    for sample in samples:
        if sample["start"] < left or sample["end"] > right:
            continue
        if first is None or any(sample[k] != first[k] for k in ("window", "worker")):
            first = sample
        longest = max(longest, sample["start"] - first["end"])
    return longest


def measure(swap, presents, retired, cycles, times):
    a, b, hz = swap["start"], swap["end"], swap["hz"]
    i = swap["serial"] - 1
    # In steady state the worker logs Present k+1 followed by Stop k.
    # Measure only the portion of those non-overlapping spans inside this swap.
    first = bisect_right(retired, a)
    last = bisect_left(presents, b) - 1
    if first < 1 or last >= len(retired) - 2:
        raise ValueError("Swap too close to startup or teardown")
    overlap = flat = 0
    for j in range(first, last):
        lo, hi = max(a, presents[j + 1]), min(b, retired[j])
        overlap += hi - lo
        if times:
            samples = cycles[bisect_left(times, lo):bisect_right(times, hi)]
            flat = max(flat, flat_ticks(samples, lo, hi))
    k = bisect_right(retired, b) - 1
    lag = b - retired[k]
    return dict(duration=b - a, post=overlap, flat=flat, switched=swap["switches"] > 0,
                lag=lag, two_back=i - k == 2, near=retired[k] >= a and lag * 20000 <= hz)


def summarize(rows, hz, sampling):
    slow = [r for r in rows if r["duration"] * 500 > hz]
    fast = [r for r in rows if r["duration"] * 500 <= hz]
    fast_switched = [r for r in fast if r["switched"]]

    def us(ticks):
        return round(ticks * 1_000_000 / hz, 2)

    def pct(group):
        if not group:
            return ""
        return round(100 * sum(r["post"] for r in group) / sum(r["duration"] for r in group), 2)

    return dict(swaps=len(rows), slow=len(slow), slow_switched=sum(r["switched"] for r in slow),
                slow_two_back=sum(r["two_back"] for r in slow),
                slow_near=sum(r["near"] for r in slow), fast_near=sum(r["near"] for r in fast),
                fast_switched=len(fast_switched),
                fast_switched_near=sum(r["near"] for r in fast_switched),
                fast_switched_total_us=us(sum(r["duration"] for r in fast_switched)),
                fast_switched_post_us=us(sum(r["post"] for r in fast_switched)),
                slow_median_lag_us=us(median(r["lag"] for r in slow)) if slow else "",
                slow_total_us=us(sum(r["duration"] for r in slow)),
                slow_post_us=us(sum(r["post"] for r in slow)),
                fast_total_us=us(sum(r["duration"] for r in fast)),
                fast_post_us=us(sum(r["post"] for r in fast)),
                slow_post_pct=pct(slow), fast_post_pct=pct(fast),
                slow_both_flat=sum(r["flat"] > 0 for r in slow) if sampling else "",
                slow_both_flat_1ms=sum(r["flat"] * 1000 >= hz for r in slow) if sampling else "")


def report(directory):
    result, frames = drift.read_frames(directory)
    runtime, pacing = result["expected_runtime"], result["pacing"]
    if (runtime["renderer"] != "OpenGL" or runtime["present_mode"] != "mailbox"
            or pacing["present_mode"] != "immediate"):
        raise ValueError("Requires OpenGL Mailbox resolved to Immediate")
    if not frames or frames[0]["music_ns"] >= 2e9 or frames[-1]["music_ns"] < 22e9:
        raise ValueError("Gameplay does not cover both sections")
    log = (directory / "data/deadsync.log").read_text(encoding="utf-8")
    if not re.search(r"Compiled gameplay lua for 'Dense pacing'.*overlays=48,", log):
        raise ValueError("Missing dense fixture")
    status = (directory / "worker.log").read_text()
    if "capture=0 reader=0 stop=0 lost=0 buffersLost=0 " not in status:
        raise ValueError("Missing or incomplete worker trace")
    swaps = records(directory / "schedule.csv")
    samples = schedule.join(frames, swaps)
    events = records(directory / "worker.csv")
    presents, retired = timeline(events, len(swaps))
    if len(swaps) != frames[-1]["submitted"]:
        raise ValueError("Failed to account for every swap")
    if any(presents[f["submitted"] - 1] * 10**9 // s["hz"] < f["draw_start_host_ns"]
           for f, s in zip(frames, samples)):
        raise ValueError("Present precedes its draw")
    cycle_file = directory / "cycles.csv"
    cycles = records(cycle_file) if cycle_file.exists() else []
    times = [r["start"] for r in cycles]
    if cycle_file.exists():
        if (not cycles or any(r["tid"] != events[0]["tid"] or r["end"] < r["start"] for r in cycles)
                or any(a["end"] >= b["start"] or a["worker"] > b["worker"] or a["window"] > b["window"]
                       for a, b in pairwise(cycles))):
            raise ValueError("Inconsistent thread cycle samples")
    hz = swaps[0]["hz"]
    focus = None
    if (directory / "focus.csv").exists():
        with (directory / "focus.csv").open(newline="") as stream:
            focus = [tuple(map(int, row)) for row in csv.reader(stream)]
    rows = []
    for section, start in (("effects", 2), ("static", 14)):
        selected = [s for f, s in zip(frames, samples) if start <= f["music_ns"] // 10**9 < start + 8]
        if not selected or (times and (times[0] > selected[0]["start"] or times[-1] < selected[-1]["end"])):
            raise ValueError("Trace does not bracket the measurement window")
        values = [measure(s, presents, retired, cycles, times) for s in selected]
        checks = [r for r in focus or [] if selected[0]["start_ns"] <= r[0] <= selected[-1]["end_ns"]]
        rows.append(dict(case=directory.name, build=result["build"]["hash"], exe_sha256=result["build"]["executable_sha256"],
                         vsync=runtime["vsync"], max_fps=runtime["max_fps"], resolved_mode=pacing["present_mode"],
                         wgl_interval=swaps[0]["interval"], refresh_millihertz=runtime["display_refresh_millihertz"],
                         section=section, start_s=start, end_s=start + 8, captured=len(frames), presents=len(presents),
                         checks=len(checks) if focus is not None else "",
                         foreground=sum(r[1] for r in checks) if checks else "",
                         visible_nine=sum(r[2] == 9 for r in checks) if checks else "",
                         sampled=bool(cycles), audio_underruns=pacing["audio_underruns"],
                         **summarize(values, hz, bool(cycles))))
    return rows


def capture(args, *, presentmon=None, cpu_mask=None):
    def wait_with_reader(game, directory, client_x, observe_client):
        with (directory / "worker.log").open("w") as log:
            tool = [args.reader, str(game.pid), directory / "worker.csv"]
            if args.cycles:
                tool.append(directory / "cycles.csv")
            try:
                reader = subprocess.Popen(tool, stdout=log, stderr=log)
            except OSError:
                game.kill()
                raise
            with reader:
                drift.wait_for_game(game, directory, client_x, observe_client, visibility=presentmon is not None)
                if reader.wait(timeout=15):
                    raise RuntimeError(f"Trace failed. See {directory / 'worker.log'}")

    def record(command, env, directory):
        env["DEADSYNC_GL_SCHEDULE"] = str(directory / "schedule.csv")
        env.pop("DEADSYNC_GL_ELAPSED", None)
        drift.capture(presentmon, command, env, directory, observe_client=True, wait=wait_with_reader,
                      cpu_mask=cpu_mask)

    args.renderer = "OpenGL"
    args.display = "Windowed"
    dense.capture(args, recorder=record)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("names", nargs="+", help="Case names under target/audio-present")
    parser.add_argument("--output", type=Path, default=drift.BASE / "opengl-worker.csv")
    parser.add_argument("--exe", type=Path, help="Record a fresh case with the Windows schedule patch")
    parser.add_argument("--reader", type=Path, default=drift.BASE / "glworker.exe")
    parser.add_argument("--cycles", action="store_true", help="Also sample cycles on both threads")
    parser.add_argument("--frames", type=int, default=39900)
    parser.add_argument("--monitor", default=r"\\.\DISPLAY1")
    parser.add_argument("--refresh", type=int, default=240000)
    args = parser.parse_args()
    if any(not re.fullmatch(r"[a-zA-Z0-9_-]+", n) for n in args.names):
        parser.error("Use case names containing letters, digits, underscores or dashes")
    if args.exe:
        if len(args.names) != 1 or args.frames < 1 or not args.reader.is_file():
            parser.error("Capture requires one fresh name, a positive draw count and the ETW reader")
        capture(args)
    elif args.cycles:
        parser.error("--cycles requires --exe")
    rows = [r for name in args.names for r in report(drift.BASE / name)]
    drift.write_csv(args.output, rows)


if __name__ == "__main__":
    main()
