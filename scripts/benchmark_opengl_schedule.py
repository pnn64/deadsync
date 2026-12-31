"""Diagnose WGL swaps in uncapped gameplay with VSync off."""
import argparse
from bisect import bisect_left, bisect_right
from collections import Counter
import csv
import json
from pathlib import Path
import re
from statistics import median

import benchmark_dense as dense
import benchmark_drift as drift
import benchmark_opengl_swap as swap


def join(frames, rows):
    """Match by submission ID and require that both timestamps fall inside the draw."""
    if not rows or rows[0]["hz"] <= 0:
        raise ValueError("Missing performance counter frequency")
    hz = rows[0]["hz"]
    for i, row in enumerate(rows):
        if row["serial"] != i + 1 or row["hz"] != hz or row["slot"] != i % 2:
            raise ValueError("Inconsistent swap sequence or slot")
        if row["interval"] != 0:
            raise ValueError("WGL swap interval must be zero")
        if row["start"] >= row["end"] or (i and row["start"] <= rows[i - 1]["end"]):
            raise ValueError("Nonmonotonic swap timestamps")
    result = []
    for i, frame in enumerate(frames):
        idx = frame["submitted"] - 1
        if not 0 <= idx < len(rows) or idx != frames[0]["submitted"] - 1 + i:
            raise ValueError("Missing draw or submission")
        row = rows[idx]
        start = row["start"] * 10**9 // hz
        end = row["end"] * 10**9 // hz
        if not frame["draw_start_host_ns"] <= start < end <= frame["present_return_host_ns"]:
            raise ValueError("Swap outside its draw")
        # A slot's query, if available, is returned at the next reuse of that slot.
        gpu = rows[idx + 2]["retired_gpu_ns"] if idx + 2 < len(rows) else 0
        result.append(dict(**row, start_ns=start, end_ns=end, gpu_ns=gpu))
    return result


def med(values):
    values = list(values)
    return median(values) if values else ""


def reasons(rows):
    counts = Counter(r["reasons"] for r in rows)
    return " ".join(f"{key:#x}={counts[key]}" for key in sorted(counts))


def gpu_windows(directory, capture):
    """Include dropped presents and avoid matching individual driver events to draws."""
    if not capture:
        return None
    stamps = [r[0] for r in capture[3]]
    with (directory / "display.csv").open(newline="") as stream:
        metrics = [(float(r["msGPUActive"]), float(r["msUntilRenderComplete"]))
                   for r in csv.DictReader(stream)]
    if not metrics or len(metrics) != len(stamps) or not any(a > 0 for a, _ in metrics):
        raise ValueError("Missing GPU tracking data")
    if any(b <= a for a, b in zip(stamps, stamps[1:])):
        raise ValueError("Unordered present events")
    return stamps, metrics


def nearby_gpu(slow, events):
    result = dict(near_gpu_active_max_ms="", near_complete_max_ms="",
                  near_gpu_active_over_2ms="", near_complete_over_2ms="")
    if events is None:
        return result
    stamps, metrics = events
    active, complete = [], []
    for s in slow:
        # Bracket the swap with one event on either side, plus all events inside it.
        left = bisect_left(stamps, s["start_ns"])
        right = bisect_right(stamps, s["end_ns"])
        if not left or right == len(stamps):
            raise ValueError("Present events do not bracket the swap")
        window = metrics[left - 1:right + 1]
        active.append(max(a for a, _ in window))
        complete.append(max(c for _, c in window))
    result.update(near_gpu_active_max_ms=max(active, default=""), near_complete_max_ms=max(complete, default=""),
                  near_gpu_active_over_2ms=sum(t > 2 for t in active),
                  near_complete_over_2ms=sum(t > 2 for t in complete))
    return result


def report(directory):
    has_pm = (directory / "display.csv").exists()
    capture = drift.load_capture(directory) if has_pm else None
    result, frames = capture[:2] if capture else drift.read_frames(directory)
    with (directory / "schedule.csv").open(newline="") as stream:
        samples = join(frames, [{k: int(v) for k, v in r.items()} for r in csv.DictReader(stream)])
    config, build, pacing = (result[k] for k in ("expected_runtime", "build", "pacing"))
    if (config["renderer"] != "OpenGL" or config["present_mode"] != "mailbox"
            or pacing["present_mode"] != "immediate"):
        raise ValueError("Requires OpenGL Mailbox resolved to Immediate")
    if not frames or frames[0]["music_ns"] >= 2e9 or frames[-1]["music_ns"] < 22e9:
        raise ValueError(f"{directory.name} needs to cover song seconds 2 through 22")
    manifest = json.loads((directory / "case.json").read_bytes())
    if dense.digest(Path(manifest["simfile"])) != manifest["simfile_sha256"]:
        raise ValueError("Changed simfile")
    log = (directory / "data/deadsync.log").read_text(encoding="utf-8")
    if not re.search(r"Compiled gameplay lua for 'Dense pacing'.*overlays=48,", log):
        raise ValueError("Missing dense fixture")
    display = {r["start_s"]: r for r in dense.report(directory, capture=capture)} if capture else {}
    gpu = gpu_windows(directory, capture)
    output = []
    for section, start in (("effects", 2), ("static", 14)):
        end = start + 8
        selected = [s for f, s in zip(frames, samples) if start <= f["music_ns"] // 10**9 < end]
        if len(selected) < 2:
            raise ValueError(f"{directory.name} missing samples for {section}")
        slow = [s for s in selected if s["end_ns"] - s["start_ns"] > 2_000_000]
        normal = [s for s in selected if s["end_ns"] - s["start_ns"] <= 2_000_000]
        row = dict(case=directory.name, build_hash=build["hash"], exe_sha256=build["executable_sha256"],
                   simfile_sha256=manifest["simfile_sha256"], display_mode=config["display_mode"],
                   vsync=config["vsync"], max_fps=config["max_fps"], resolved_mode=pacing["present_mode"],
                   wgl_interval=selected[0]["interval"], refresh_millihertz=config["display_refresh_millihertz"],
                   presentmon=has_pm, captured=len(frames), section=section, start_s=start, end_s=end,
                   draws=len(selected), draws_per_s=round(len(selected) / 8, 2),
                   audio_underruns=pacing["audio_underruns"], audio_clock_fallbacks=pacing["audio_clock_fallbacks"],
                   audio_sanity_failures=pacing["audio_sanity_failures"])
        row.update(swaps_over_2ms=len(slow),
                   swaps_over_3ms=sum(s["end_ns"] - s["start_ns"] > 3_000_000 for s in slow),
                   slow_switched=sum(s["switches"] > 0 for s in slow),
                   normal_switched=sum(s["switches"] > 0 for s in normal),
                   slow_wait_masks=reasons(slow),
                   slow_median_cycles=med(s["cycles"] for s in slow),
                   normal_median_cycles=med(s["cycles"] for s in normal))
        # Windows KWAIT_REASON bits identify categories, not the object being waited on.
        row.update(slow_user_request=sum(bool(s["reasons"] & (1 << 6)) for s in slow),
                   slow_preempted=sum(bool(s["reasons"] & (1 << 32)) for s in slow),
                   normal_user_request=sum(bool(s["reasons"] & (1 << 6)) for s in normal),
                   normal_preempted=sum(bool(s["reasons"] & (1 << 32)) for s in normal),
                   slow_median_ms=med(round((s["end_ns"] - s["start_ns"]) / 1e6, 4) for s in slow),
                   slow_max_ms=max((round((s["end_ns"] - s["start_ns"]) / 1e6, 4) for s in slow), default=""))
        timers = [s["gpu_ns"] for s in selected if s["gpu_ns"]]
        timed_slow = [s["gpu_ns"] for s in slow if s["gpu_ns"]]
        row.update(gl_timed=len(timers), gl_slow_timed=len(timed_slow),
                   gl_median_ms=round(median(timers) / 1e6, 4) if timers else "",
                   gl_slow_max_ms=round(max(timed_slow) / 1e6, 4) if timed_slow else "",
                   gl_slow_over_2ms=sum(t > 2e6 for t in timed_slow) if timers else "")
        row.update(nearby_gpu(slow, gpu))
        row["display_gap_median_ms"] = ""
        if capture:
            times = [ts for qpc, ts, _ in capture[3]
                     if ts is not None and selected[0]["start_ns"] <= qpc <= selected[-1]["end_ns"]]
            if len(times) >= 2:
                row["display_gap_median_ms"] = round(median(b - a for a, b in zip(times, times[1:])) / 1e6, 4)
        row.update({key: display[start][key] if display else "" for key in swap.OUTPUT_FIELDS})
        output.append(row)
    return output


def capture(args):
    def record(command, env, directory):
        env["DEADSYNC_GL_SCHEDULE"] = str(directory / "schedule.csv")
        if args.elapsed:
            env["DEADSYNC_GL_ELAPSED"] = "1"
        else:
            env.pop("DEADSYNC_GL_ELAPSED", None)
        drift.capture(args.presentmon, command, env, directory,
                      observe_client=not args.game_only, track_gpu=True)

    args.renderer = "OpenGL"
    if args.game_only:
        args.presentmon = None
    dense.capture(args, recorder=record)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("names", nargs="+", help="Case names under target/audio-present")
    parser.add_argument("--output", type=Path, default=drift.BASE / "opengl-schedule.csv")
    parser.add_argument("--exe", type=Path, help="Record one new case with the schedule patch")
    parser.add_argument("--game-only", action="store_true", help="Capture without PresentMon")
    parser.add_argument("--elapsed", action="store_true", help="Enable GL_TIME_ELAPSED queries")
    parser.add_argument("--display", choices=("Windowed", "Borderless", "Exclusive"), default="Windowed")
    parser.add_argument("--frames", type=int, default=40300)
    parser.add_argument("--monitor", default=r"\\.\DISPLAY1")
    parser.add_argument("--refresh", type=int, default=240000)
    parser.add_argument("--presentmon", type=Path, default=drift.ROOT / "target/PresentMon-2.6.1-x64.exe")
    args = parser.parse_args()
    if any(not re.fullmatch(r"[a-zA-Z0-9_-]+", n) for n in args.names):
        parser.error("Use case names containing letters, digits, underscores or dashes")
    if args.exe:
        if len(args.names) != 1 or args.frames < 1:
            parser.error("Capture requires one fresh name and a positive draw count")
        if not args.game_only and not args.presentmon.is_file():
            parser.error("Capture requires PresentMon or --game-only")
        capture(args)
    elif args.game_only or args.elapsed:
        parser.error("Capture options require --exe")
    rows = [r for name in args.names for r in report(drift.BASE / name)]
    drift.write_csv(args.output, rows)


if __name__ == "__main__":
    main()
