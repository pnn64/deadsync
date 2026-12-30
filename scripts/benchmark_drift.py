"""Join uncapped --perf-case gameplay samples to PresentMon's v1 QPC events."""
import argparse
from bisect import bisect_right
from collections import Counter, defaultdict
import csv
import ctypes
import json
from pathlib import Path
import re
import statistics
import subprocess
import time

from benchmark_present import BASE, ROOT, fixture, launch, quantiles


def track_client(game, x, directory):
    """Observe the benchmark window. Only reposition when given a target x."""
    from ctypes import wintypes as w

    user = ctypes.windll.user32
    callback = ctypes.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
    runtime = json.loads((directory / "case.json").read_bytes())["expected_runtime"]
    expected_size = (runtime["display_width"], runtime["display_height"])
    window = None

    @callback
    def find(hwnd, _):
        nonlocal window
        owner = w.DWORD()
        user.GetWindowThreadProcessId(w.HWND(hwnd), ctypes.byref(owner))
        if owner.value == game.pid and user.IsWindowVisible(w.HWND(hwnd)):
            # Some builds have a second visible HWND with a zero-size client.
            bounds = w.RECT()
            if (user.GetClientRect(w.HWND(hwnd), ctypes.byref(bounds))
                    and (bounds.right, bounds.bottom) == expected_size):
                window = w.HWND(hwnd)
                return False
        return True

    deadline = time.monotonic() + 8
    while window is None:
        user.EnumWindows(find, 0)
        if time.monotonic() > deadline:
            raise RuntimeError("No visible performance case window")
        time.sleep(0.05)

    def origin():
        point = w.POINT()
        if not user.ClientToScreen(window, ctypes.byref(point)):
            raise ctypes.WinError()
        return point.x, point.y

    # Startup can finish positioning a window after it first becomes visible.
    # Make the adjustment during the chart's lead-in and recheck it.
    initial = origin()
    if x is not None:
        time.sleep(5)
    before = origin()
    if x is not None and x != before[0]:
        outer = w.RECT()
        if not user.GetWindowRect(window, ctypes.byref(outer)):
            raise ctypes.WinError()
        # SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE. Leave size and focus alone.
        if not user.SetWindowPos(window, None, outer.left + x - before[0], outer.top,
                                 0, 0, 0x0015):
            raise ctypes.WinError()
    after = origin()
    expected = initial if x is None else (x, before[1])
    samples = [after]
    deadline = time.monotonic() + 110
    while game.poll() is None and time.monotonic() < deadline:
        try:
            game.wait(timeout=1)
        except subprocess.TimeoutExpired:
            if user.IsWindowVisible(window):
                samples.append(origin())
    (directory / "client.json").write_text(json.dumps(
        dict(initial=initial, before=before, after=after, size=expected_size, samples=samples,
             observe_only=x is None)))
    if any(point != expected for point in samples):
        raise RuntimeError(f"Client moved during the capture. See {directory / 'client.json'}")


def capture(monitor, command, env, directory, *, client_x=None, observe_client=False):
    frequency = ctypes.c_longlong()
    if not ctypes.windll.kernel32.QueryPerformanceFrequency(ctypes.byref(frequency)):
        raise OSError("QueryPerformanceFrequency failed")
    (directory / "frequency.txt").write_text(str(frequency.value))
    with subprocess.Popen(command, env=env) as game, (directory / "presentmon.log").open("w") as log:
        session = ["--session_name", f"DeadSync-{game.pid}-{time.perf_counter_ns()}"]
        recorder = subprocess.Popen([
            monitor, *session, "--process_id", str(game.pid), "--v1_metrics", "--qpc_time",
            "--no_console_stats", "--no_track_gpu", "--set_circular_buffer_size", "16384",
            "--output_file", directory / "display.csv",
            "--timed", "125", "--terminate_after_timed", "--terminate_on_proc_exit",
        ], stdout=log, stderr=log)
        try:
            tracking = client_x is not None or observe_client
            if tracking:
                track_client(game, client_x, directory)
            if game.wait(timeout=2 if tracking else 120):
                raise RuntimeError(f"Game failed. See {directory / 'data/deadsync.log'}")
        except BaseException:
            if game.poll() is None:
                game.kill()
            raise
        finally:
            # A non-elevated ETW session can miss the process exit event.
            try:
                recorder.wait(timeout=2)
            except subprocess.TimeoutExpired:
                subprocess.run([monitor, *session, "--terminate_existing_session"],
                               stdout=log, stderr=log, check=True, timeout=10)
                recorder.wait(timeout=10)
        if recorder.returncode or not (directory / "display.csv").exists():
            raise RuntimeError(f"PresentMon failed. See {directory / 'presentmon.log'}")


def run(name, exe, renderer, mode, count, template, monitor, refresh, presentmon,
        *, display="Windowed", size=(1600, 900), vulkan_wait=None, client_x=None, observe_client=False):
    if client_x is not None and observe_client:
        raise ValueError("Passive observation cannot reposition the client")
    if client_x is not None and display != "Windowed":
        raise ValueError("Client positioning requires windowed mode")
    launch(exe, name, renderer, mode, 0, count, fixture(), monitor, refresh, template,
           lambda *args: capture(presentmon, *args, client_x=client_x, observe_client=observe_client),
           display=display, size=size, vulkan_wait=vulkan_wait)


def read_frames(directory):
    results = directory / "results"
    result = json.loads((results / "result.json").read_bytes())
    settings = result["expected_runtime"]
    if settings["vsync"] or settings["max_fps"] or result["music_rate"] != 1.0:
        raise ValueError(f"{directory.name} requires 1x playback with VSync and frame cap off")
    path = results / "drift.csv"  # Minimal instrumentation backported to older tags.
    if not path.exists():
        path = results / "frames.csv"
    with path.open(newline="") as stream:
        frames = [{k: int(v) for k, v in r.items()} for r in csv.DictReader(stream)]
    if len(frames) != result["measured_frames"]:
        raise ValueError(f"Incomplete gameplay trace in {directory}")
    # 0.6.1641 has both the backported clock trace and per-draw queue stats.
    # Check row identity before combining them. 0.6.177 only has the former.
    if path.name == "drift.csv" and (results / "frames.csv").exists():
        with (results / "frames.csv").open(newline="") as stream:
            for i, (frame, raw) in enumerate(zip(frames, csv.DictReader(stream), strict=True)):
                if int(raw["frame"]) != i or any(frame[key] != int(raw[key])
                                                 for key in ("present_us", "gpu_wait_us")):
                    raise ValueError(f"{directory.name}: mismatched timing rows at {i}")
                for key in ("submitted", "completed", "in_flight", "acquire_us"):
                    frame[key] = int(raw[key])
    return result, frames


def join_events(directory, frames):
    # Match the Present event inside each draw, never the closest frame by
    # time. Missing events must not shift all subsequent matches by one.
    frequency = int((directory / "frequency.txt").read_text())
    starts = [r["draw_start_host_ns"] for r in frames]
    if not frequency or any(b <= a for a, b in zip(starts, starts[1:])):
        raise ValueError(f"Invalid timestamps in {directory}")
    matches, trace = {}, []
    with (directory / "display.csv").open(newline="") as stream:
        for event in csv.DictReader(stream):
            present = int(event["QPCTime"]) * 1_000_000_000 // frequency
            delay = round(float(event["msUntilDisplayed"]) * 1e6)
            shown = present + delay if event["Dropped"] == "0" and delay > 0 else None
            trace.append((present, shown, event["PresentMode"]))
            i = bisect_right(starts, present) - 1
            if i < 0 or present > frames[i]["draw_return_host_ns"]:
                continue
            if i in matches:
                matches[i] = None  # ambiguous draw
                continue
            matches[i] = trace[-1]
    return matches, trace


def analyze(directory, start, end, outliers=None):
    result, frames = read_frames(directory)
    if frames[0]["music_ns"] >= start * 10**9 or frames[-1]["music_ns"] < end * 10**9:
        raise ValueError(f"{directory.name} does not cover seconds {start} through {end}")
    events, trace = join_events(directory, frames)
    config = result["expected_runtime"]
    selected = [i for i, frame in enumerate(frames)
                if frame["audio_sample_host_ns"] and start <= frame["music_ns"] // 10**9 < end]
    paired = [i for i in selected if events.get(i)]
    shown = [i for i in paired if events[i][1] is not None]
    if not selected or len(shown) < 100:
        raise ValueError(f"{directory.name}: {len(paired)} unique matches for {len(selected)} "
                         f"game frames and {len(shown)} displayed. Check capture coverage.")
    first = frames[selected[0]]["draw_start_host_ns"]
    last = frames[selected[-1]]["draw_return_host_ns"]
    window = [event for event in trace if first <= event[0] <= last]
    displayed = [event for event in window if event[1] is not None]
    # Display cadence belongs to the event stream. A driver event outside a
    # CPU draw interval must not be mistaken for a skipped monitor refresh.
    modes = Counter(e[2] for e in displayed)
    gaps = [b[1] - a[1] for a, b in zip(displayed, displayed[1:])]
    if len(window) != len(selected) or len(displayed) < 100:
        raise ValueError(f"{directory.name}: {len(window)} events for {len(selected)} draws")
    # The GL driver can present asynchronously, even outside SwapBuffers.
    # Omit per-image sample ages when frame identity is uncertain.
    link = config["renderer"].startswith("Vulkan")
    if link and (len(paired) != len(selected) or len(shown) != len(displayed)):
        raise ValueError(f"{directory.name}: ambiguous frame identity")
    if link and "present_return_host_ns" in frames[0]:
        for i in shown:
            dt = frames[i]["present_return_host_ns"] - events[i][0]
            if not 0 <= dt <= (frames[i]["present_us"] + 1) * 1000:
                raise ValueError(f"{directory.name}: event outside present call on frame {i}")
    ages = [events[i][1] - frames[i]["audio_sample_host_ns"] for i in shown] if link else []
    steps = [frames[b]["music_ns"] - frames[a]["music_ns"] for a, b in zip(shown, shown[1:])] if link else []
    if (ages and min(ages) < 0) or min(gaps) <= 0:
        raise ValueError(f"Check clock domains and event ordering for {directory.name}")
    # Display QPC and song time have different origins. Within a run at 1x
    # their difference should be constant. Look for shifts even when the
    # beginning and end agree, and separate sustained changes from single images.
    phase = {}
    bins = defaultdict(list)
    baseline = 0
    if link:
        for i in shown:
            phase[i] = events[i][1] - frames[i]["music_ns"]
            bins[frames[i]["music_ns"] // 100_000_000].append(phase[i])
        if len(bins) != (end - start) * 10:
            raise ValueError(f"{directory.name}: missing 100 ms display window")
        baseline = statistics.median(v for i, v in phase.items()
                                     if frames[i]["music_ns"] < (start + 3) * 10**9)
    offsets = [abs(v - baseline) for v in phase.values()]
    if link and outliers is not None:
        for j, i in enumerate(shown):
            if offsets[j] <= 2_000_000:
                continue
            present, display, _ = events[i]
            frame = frames[i]
            following = shown[j + 1] if j + 1 < len(shown) else None
            outliers.append(dict(
                case=directory.name, frame=i, song_s=round(frame["music_ns"] / 1e9, 6),
                phase_ms=round((phase[i] - baseline) / 1e6, 4),
                next_phase_ms=round((phase[following] - baseline) / 1e6, 4) if following else "",
                display_gap_ms=round(gaps[j - 1] / 1e6, 4) if j else "",
                next_gap_ms=round(gaps[j] / 1e6, 4) if following else "",
                sample_to_event_ms=round((present - frame["audio_sample_host_ns"]) / 1e6, 4),
                event_to_display_ms=round((display - present) / 1e6, 4),
                sample_to_draw_return_ms=round((frame["draw_return_host_ns"]
                                                - frame["audio_sample_host_ns"]) / 1e6, 4),
                present_us=frame["present_us"], gpu_wait_us=frame["gpu_wait_us"],
                in_flight=frame.get("in_flight", ""),
            ))
    by_second = defaultdict(list)
    for i in selected:
        by_second[frames[i]["music_ns"] // 10**9].append(i)
    medians, deviations = [], []
    for second in range(start, end):
        indexes = by_second[second]
        visible = [i for i in indexes if events.get(i) and events[i][1] is not None]
        if not indexes or (link and not visible):
            raise ValueError(f"Missing display events at {second}s")
        # Compare change in audio progression with host elapsed time at rate 1.
        # A constant difference in clock epochs has no effect on the change.
        audio = statistics.median(frames[i]["music_ns"] - frames[i]["audio_sample_host_ns"]
                                  for i in indexes)
        deviations.extend(abs(frames[i]["music_ns"] - frames[i]["audio_sample_host_ns"] - audio)
                          for i in indexes)
        age = statistics.median(events[i][1] - frames[i]["audio_sample_host_ns"] for i in visible) if link else None
        if not medians:
            reference = audio
        n = len(visible) if link else ""
        medians.append(dict(case=directory.name, song_s=second, matched_displayed=n,
                            age_ms=round(age / 1e6, 4) if link else "",
                            phase_ms=round((statistics.median(phase[i] for i in visible)
                                            - baseline) / 1e6, 4) if link else "",
                            audio_change_ms=round((audio - reference) / 1e6, 4)))
    def change(key):
        return round(statistics.median(r[key] for r in medians[-3:])
                     - statistics.median(r[key] for r in medians[:3]), 4)
    client = directory / "client.json"
    position = json.loads(client.read_bytes()) if client.exists() else {}
    x, y = position.get("after", ("", ""))
    if (position.get("observe_only") and position["initial"] != [x, y]
            or any(point != [x, y] for point in position.get("samples", []))):
        raise ValueError(f"{directory.name}: window moved during the capture")
    row = dict(
        case=directory.name, version=result["build"]["version"],
        exe_sha256=result["build"]["executable_sha256"],
        display_mode=config.get("display_mode", ""), width=config.get("display_width", ""),
        height=config.get("display_height", ""), refresh_millihertz=config["display_refresh_millihertz"],
        wait_override=config.get("vulkan_wait_after_present", ""),
        client_x=x, client_y=y, observe_only=position.get("observe_only", ""),
        renderer=config["renderer"], policy=config["present_mode"],
        resolved_mode=result["pacing"]["present_mode"], windows_mode=modes.most_common(1)[0][0],
        other_modes=len(displayed) - modes.most_common(1)[0][1],
        start_s=start, end_s=end, attempts=len(selected), matched=len(paired), shown=len(displayed),
        shown_per_s=round(len(displayed) / (end - start), 2),
        age_change_ms=change("age_ms") if link else "", audio_change_ms=change("audio_change_ms"),
        phase_change_ms=change("phase_ms") if link else "",
        phase_100ms_peak_ms=round(max(abs(statistics.median(v) - baseline)
                                      for v in bins.values()) / 1e6, 4) if link else "",
        phase_over_1ms=sum(v > 1_000_000 for v in offsets) if link else "",
        phase_over_2ms=sum(v > 2_000_000 for v in offsets) if link else "",
        long_gaps=sum(g * config["display_refresh_millihertz"] > 1_500_000_000_000 for g in gaps),
    )
    row.update(quantiles("phase_abs", offsets))
    row.update(quantiles("age", ages))
    row.update(quantiles("audio_deviation", deviations))
    row.update(quantiles("display_gap", gaps))
    row.update(quantiles("motion_error", (abs(s - g) for s, g in zip(steps, gaps))))
    # Keep displayed song progression separate from timestamp irregularity.
    # A short/long display event pair can make the latter look much worse.
    period = 1_000_000_000_000 / config["display_refresh_millihertz"]
    row.update(quantiles("song_step_error", (abs(s - period) for s in steps)))
    row.update(quantiles("display_gap_error", (abs(g - period) for g in gaps)))
    row["display_gap_over_1ms"] = sum(abs(g - period) > 1e6 for g in gaps)
    row["song_step_over_1ms"] = sum(abs(s - period) > 1e6 for s in steps) if link else ""
    # Look for pairs that recover on the next image and their recurrence
    # in units of displayed frames, without assuming a second refresh rate.
    pairs = [j for j, (a, b) in enumerate(zip(gaps, gaps[1:]))
             if a < period - 1e6 and b > period + 1e6]
    spacing = Counter(b - a for a, b in zip(pairs, pairs[1:]))
    row["short_long_pairs"] = len(pairs)
    row["pair_spacing_frames"], row["pair_spacing_count"] = (
        spacing.most_common(1)[0] if spacing else ("", 0))
    row["pair_median_ms"] = (round(statistics.median(gaps[j] + gaps[j + 1] for j in pairs)
                                   / 1e6, 4) if pairs else "")
    row.update(quantiles("sample_to_event", (events[i][0] - frames[i]["audio_sample_host_ns"] for i in shown if link)))
    row.update(quantiles("event_to_display", (e[1] - e[0] for e in displayed)))
    # This counter reports what the game observed at draw return. It is
    # distinct from the number of images waiting on the Windows compositor.
    depths = Counter(frames[i]["in_flight"] for i in selected) if link and "in_flight" in frames[0] else {}
    if "vulkan_wait_after_present" in config:
        expected_zeros = len(selected) if config["vulkan_wait_after_present"] else 0
        if not depths or depths[0] != expected_zeros:
            raise ValueError(f"{directory.name}: queue observations disagree with Vulkan wait override")
    row.update(in_flight_zero=depths[0] if depths else "",
               in_flight_one=depths[1] if depths else "",
               in_flight_two_plus=len(selected) - depths[0] - depths[1] if depths else "",
               shown_two_plus=sum(frames[i]["in_flight"] >= 2 for i in shown) if depths else "",
               gpu_wait_over_1ms=sum(frames[i]["gpu_wait_us"] > 1000 for i in selected)
               if "gpu_wait_us" in frames[0] else "")
    for key in ("gpu_wait", "acquire", "present"):
        row.update(quantiles(key, (frames[i][key + "_us"] * 1000 for i in selected
                                   if key + "_us" in frames[i])))
    return row, medians


def write_csv(path, rows):
    with path.open("w", newline="") as stream:
        if not rows:
            return
        writer = csv.DictWriter(stream, fieldnames=rows[0], lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("names", nargs="+", help="unique case name, or existing cases for --report-only")
    parser.add_argument("--exe", type=Path, default=ROOT / "target/release/deadsync.exe")
    parser.add_argument("--presentmon", type=Path, default=ROOT / "target/PresentMon-2.6.1-x64.exe")
    parser.add_argument("--renderer", default="Vulkan")
    parser.add_argument("--mode", choices=["mailbox", "immediate"], default="mailbox")
    parser.add_argument("--frames", type=int, default=38000)
    parser.add_argument("--monitor", default=r"\\.\DISPLAY1")
    parser.add_argument("--refresh", type=int, default=240000)
    parser.add_argument("--display", choices=["Windowed", "Borderless", "Exclusive"], default="Windowed")
    parser.add_argument("--size", type=int, nargs=2, metavar=("WIDTH", "HEIGHT"))
    parser.add_argument("--vulkan-wait", action=argparse.BooleanOptionalAction,
                        help="Override the post-present GPU wait for a Vulkan performance case")
    placement = parser.add_mutually_exclusive_group()
    placement.add_argument("--client-x", type=int, help="Windowed client left edge in screen pixels")
    placement.add_argument("--observe-client", action="store_true", help="Record position without moving the window")
    parser.add_argument("--start", type=int, default=2)
    parser.add_argument("--end", type=int, default=14)
    parser.add_argument("--report-only", action="store_true")
    args = parser.parse_args()
    if args.end - args.start < 6 or any(not re.fullmatch(r"[a-zA-Z0-9_-]+", n) for n in args.names):
        parser.error("Use case names containing letters, digits, underscores or dashes and at least 6 seconds")
    if not args.report_only:
        if len(args.names) != 1 or not args.presentmon.is_file():
            parser.error("Capture needs one case name and the PresentMon console executable")
        if args.vulkan_wait is not None and args.renderer.lower() != "vulkan":
            parser.error("The wait override requires native Vulkan")
        if args.client_x is not None and args.display != "Windowed":
            parser.error("--client-x requires Windowed mode")
        name = args.names[0]
        size = args.size or ((1600, 900) if args.display == "Windowed" else (1920, 1080))
        template = launch(args.exe.resolve(), name + "-setup", args.renderer, args.mode, 0,
                          100, fixture(), args.monitor, args.refresh, display=args.display, size=size)
        run(name, args.exe.resolve(), args.renderer, args.mode, args.frames, template,
            args.monitor, args.refresh, args.presentmon.resolve(), display=args.display, size=size,
            vulkan_wait=args.vulkan_wait, client_x=args.client_x, observe_client=args.observe_client)
    rows, timeseries, outliers = [], [], []
    for name in args.names:
        row, seconds = analyze(BASE / name, args.start, args.end, outliers)
        rows.append(row)
        timeseries.extend(seconds)
        detail = (f"median age {row['age_p50_ms']} ms  phase change {row['phase_change_ms']} ms  "
                  f"peak 100 ms shift {row['phase_100ms_peak_ms']} ms  "
                  f"p95 motion error {row['motion_error_p95_ms']} ms"
                  if row["age_p50_ms"] != "" else "unpaired display events")
        print(f"{name}  displayed {row['shown_per_s']}/s  p99 gap {row['display_gap_p99_ms']} ms  "
              f"audio change {row['audio_change_ms']} ms  {detail}")
    write_csv(BASE / "drift.csv", rows)
    write_csv(BASE / "drift-seconds.csv", timeseries)
    write_csv(BASE / "drift-outliers.csv", outliers)


if __name__ == "__main__":
    main()
