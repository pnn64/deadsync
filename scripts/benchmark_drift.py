"""Join uncapped --perf-case gameplay samples to PresentMon's v1 QPC events."""
import argparse
from bisect import bisect_right
from collections import Counter, defaultdict
from contextlib import contextmanager
import csv
import ctypes
import json
from pathlib import Path
import re
import statistics
import subprocess
import time
from typing import NamedTuple

from benchmark_present import BASE, ROOT, fixture, launch, quantiles


def track_client(game, x, directory, *, visibility=False):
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
    focus = []
    if visibility:
        user.GetForegroundWindow.restype = user.WindowFromPoint.restype = w.HWND
        user.WindowFromPoint.argtypes = [w.POINT]
        width, height = expected_size
        dx, dy = min(100, width // 4), min(80, height // 4)
    deadline = time.monotonic() + 110
    while game.poll() is None and time.monotonic() < deadline:
        try:
            game.wait(timeout=0.5 if visibility else 1)
        except subprocess.TimeoutExpired:
            if user.IsWindowVisible(window):
                samples.append(origin())
                if visibility:
                    left, top = samples[-1]
                    visible = sum(user.WindowFromPoint(w.POINT(left + i, top + j)) == window.value
                                  for i in (dx, width // 2, width - dx)
                                  for j in (dy, height // 2, height - dy))
                    focus.append((time.perf_counter_ns(), int(user.GetForegroundWindow() == window.value), visible))
    if visibility:
        with (directory / "focus.csv").open("w", newline="") as stream:
            csv.writer(stream).writerows(focus)
    (directory / "client.json").write_text(json.dumps(
        dict(initial=initial, before=before, after=after, size=expected_size, samples=samples,
             observe_only=x is None)))
    if any(point != expected for point in samples):
        raise RuntimeError(f"Client moved during the capture. See {directory / 'client.json'}")


def wait_for_game(game, directory, client_x, observe_client, *, visibility=False):
    try:
        tracking = client_x is not None or observe_client
        if tracking:
            track_client(game, client_x, directory, visibility=visibility)
        if game.wait(timeout=2 if tracking else 120):
            raise RuntimeError(f"Game failed. See {directory / 'data/deadsync.log'}")
    except BaseException:
        if game.poll() is None:
            game.kill()
        raise


@contextmanager
def game_process(command, env, cpu_mask=None):
    """Constrain only the game on Windows. The recorders keep their normal CPU access."""
    if cpu_mask is None:
        with subprocess.Popen(command, env=env) as game:
            yield game
        return
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    bits = ctypes.c_size_t

    def affinity(handle):
        process, system = bits(), bits()
        if not kernel.GetProcessAffinityMask(ctypes.c_void_p(handle), ctypes.byref(process), ctypes.byref(system)):
            raise ctypes.WinError(ctypes.get_last_error())
        return process.value

    def assign(mask):
        if not kernel.SetProcessAffinityMask(ctypes.c_void_p(-1), bits(mask)):
            raise ctypes.WinError(ctypes.get_last_error())

    original = affinity(-1)
    if cpu_mask <= 0 or cpu_mask & original != cpu_mask:
        raise ValueError(f"CPU mask must be a nonempty subset of {original:#x}")
    # Windows inherits the launching process's affinity. Restore it immediately
    # after CreateProcess, including when the executable fails to start.
    assign(cpu_mask)
    try:
        game = subprocess.Popen(command, env=env)
    finally:
        assign(original)
    with game:
        try:
            if affinity(game._handle) != cpu_mask:
                raise RuntimeError("Game did not inherit requested CPU mask")
            yield game
        except BaseException:
            if game.poll() is None:
                game.kill()
            raise


def capture(monitor, command, env, directory, *, client_x=None, observe_client=False,
            track_gpu=False, wait=wait_for_game, cpu_mask=None):
    if monitor is None:
        with game_process(command, env, cpu_mask) as game:
            wait(game, directory, client_x, observe_client)
        return
    frequency = ctypes.c_longlong()
    if not ctypes.windll.kernel32.QueryPerformanceFrequency(ctypes.byref(frequency)):
        raise OSError("QueryPerformanceFrequency failed")
    (directory / "frequency.txt").write_text(str(frequency.value))
    with game_process(command, env, cpu_mask) as game, (directory / "presentmon.log").open("w") as log:
        session = ["--session_name", f"DeadSync-{game.pid}-{time.perf_counter_ns()}"]
        recorder = subprocess.Popen([
            monitor, *session, "--process_id", str(game.pid), "--v1_metrics", "--qpc_time",
            "--no_console_stats", *([] if track_gpu else ["--no_track_gpu"]),
            "--set_circular_buffer_size", "16384",
            "--output_file", directory / "display.csv",
            "--timed", "125", "--terminate_after_timed", "--terminate_on_proc_exit",
        ], stdout=log, stderr=log)
        try:
            wait(game, directory, client_x, observe_client)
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
        *, display="Windowed", size=(1600, 900), vulkan_wait=None, client_x=None,
        observe_client=False, warmup=256, software_threads=None):
    if client_x is not None and observe_client:
        raise ValueError("Passive observation cannot reposition the client")
    if client_x is not None and display != "Windowed":
        raise ValueError("Client positioning requires windowed mode")
    # The software framebuffer has no PresentMon swap chain.
    if renderer.lower() == "software":
        presentmon = None
    launch(exe, name, renderer, mode, 0, count, fixture(), monitor, refresh, template,
           lambda *args: capture(presentmon, *args, client_x=client_x, observe_client=observe_client),
           display=display, size=size, vulkan_wait=vulkan_wait, warmup=warmup,
           software_threads=software_threads)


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
    # Later tags have both the backported clock trace and per-draw queue stats.
    # Check row identity before combining them. 0.6.177 only has the former.
    if path.name == "drift.csv" and (results / "frames.csv").exists():
        with (results / "frames.csv").open(newline="") as stream:
            for i, (frame, raw) in enumerate(zip(frames, csv.DictReader(stream), strict=True)):
                if int(raw["frame"]) != i or any(frame[key] != int(raw[key])
                                                 for key in ("present_us", "gpu_wait_us")):
                    raise ValueError(f"{directory.name}: mismatched timing rows at {i}")
                for key in ("submitted", "completed", "in_flight", "acquire_us", "flags"):
                    frame[key] = int(raw[key])
                for key in ("vertices", "asset_upload_us"):
                    if key in raw:
                        frame[key] = int(raw[key])
    return result, frames


class EventDetails(NamedTuple):
    runtime: str
    tearing: bool
    api_ns: int
    chain: str
    interval_ns: int


def join_events(directory, frames, details=None):
    # Match the Present event inside each draw, never the closest frame by
    # time. Missing events must not shift all subsequent matches by one.
    frequency = int((directory / "frequency.txt").read_text())
    starts = [r["draw_start_host_ns"] for r in frames]
    if frequency <= 0 or any(b <= a for a, b in zip(starts, starts[1:])):
        raise ValueError(f"Invalid timestamps in {directory}")
    matches, trace = {}, []
    with (directory / "display.csv").open(newline="") as stream:
        for event in csv.DictReader(stream):
            present = int(event["QPCTime"]) * 1_000_000_000 // frequency
            delay = round(float(event["msUntilDisplayed"]) * 1e6)
            shown = present + delay if event["Dropped"] == "0" and delay > 0 else None
            if details is not None:
                details[present] = EventDetails(
                    event.get("Runtime", ""), event.get("AllowsTearing") == "1",
                    round(float(event.get("msInPresentAPI", 0)) * 1e6),
                    event.get("SwapChainAddress", ""),
                    round(float(event.get("msBetweenPresents", 0)) * 1e6))
            trace.append((present, shown, event["PresentMode"]))
            i = bisect_right(starts, present) - 1
            if i < 0 or present > frames[i]["draw_return_host_ns"]:
                continue
            if i in matches:
                matches[i] = None  # ambiguous draw
                continue
            matches[i] = trace[-1]
    return matches, trace


def displayed_song_lags(frames, events, shown):
    """Interpolate the running song clock at display without extrapolating past the trace."""
    sampled = [r for r in frames if r["audio_sample_host_ns"]]
    hosts = [r["audio_sample_host_ns"] for r in sampled]
    if any(b <= a for a, b in zip(hosts, hosts[1:])):
        raise ValueError("Non-monotonic gameplay sample timestamps")
    for i in shown:
        display = events[i][1]
        j = bisect_right(hosts, display)
        if j == 0 or j == len(hosts):
            continue
        before, after = sampled[j - 1], sampled[j]
        fraction = (display - hosts[j - 1]) / (hosts[j] - hosts[j - 1])
        advance = fraction * (after["music_ns"] - before["music_ns"])
        yield before["music_ns"] - frames[i]["music_ns"] + advance


def order_estimate(frames, warmup, selected, trace, details):
    """Conditional estimate for a driver thread. Never substitute this for a verified join."""
    empty = dict(order_shown="", order_previous_too_early="", order_age_p50_ms="",
                 order_motion_p95_ms="", order_motion_p999_ms="", order_motion_over_1ms="",
                 order_two_draw_steps="", order_song_step_p05_ms="", order_song_step_p95_ms="")
    # The complete v1 captures here have one fewer event than warmup +
    # measured draws. Reject a count mismatch, a discontinuity, a second
    # swap chain or any deferred draw, including outside the analysis window.
    if (warmup < 2 or len(trace) != len(frames) + warmup - 1
            or any(r.get("flags", 0) & 32 for r in frames)
            or len({d.chain for d in details.values()}) != 1
            or any(b[0] <= a[0] or abs(b[0] - a[0] - details[b[0]].interval_ns) > 1
                   for a, b in zip(trace, trace[1:]))):
        return empty
    # Include dropped presents in the sequence. Require causality for every
    # draw, and that shifting one event earlier would violate causality.
    ordered = trace[warmup - 1:]
    if any(e[0] < r["draw_start_host_ns"] for r, e in zip(frames, ordered)):
        return empty
    early = sum(trace[i + warmup - 2][0] < r["audio_sample_host_ns"] for i, r in enumerate(frames))
    if not early:
        return empty
    shown = [i for i in selected if ordered[i][1] is not None]
    if len(shown) < 100:
        return empty
    ages = [ordered[i][1] - frames[i]["audio_sample_host_ns"] for i in shown]
    phases = [ordered[i][1] - frames[i]["music_ns"] for i in shown]
    motion = [abs(b - a) for a, b in zip(phases, phases[1:])]
    steps = sorted(frames[b]["music_ns"] - frames[a]["music_ns"] for a, b in zip(shown, shown[1:]))
    errors = quantiles("motion", motion)
    return dict(order_shown=len(shown), order_previous_too_early=early,
                order_age_p50_ms=quantiles("age", ages)["age_p50_ms"],
                order_motion_p95_ms=errors["motion_p95_ms"],
                order_motion_p999_ms=errors["motion_p999_ms"],
                order_motion_over_1ms=sum(m > 1e6 for m in motion),
                order_two_draw_steps=sum(b - a == 2 for a, b in zip(shown, shown[1:])),
                order_song_step_p05_ms=round(steps[(len(steps) * 5 - 1) // 100] / 1e6, 4),
                order_song_step_p95_ms=round(steps[(len(steps) * 95 - 1) // 100] / 1e6, 4))


def motion_sources(frames, events, shown):
    """Compare successive images across the three intervals that make up phase."""
    values = []
    after = defaultdict(list)
    for i in shown:
        sample = frames[i]["audio_sample_host_ns"]
        event, display, _ = events[i]
        values.append((frames[i]["music_ns"] - sample, event - sample, display - event))
        if frames[i].get("flags") is not None:
            j = i
            while j and frames[j - 1]["flags"] & 32:
                j -= 1
            after[i - j].append(display - sample)
    steps = [tuple(abs(b - a) for a, b in zip(left, right))
             for left, right in zip(values, values[1:])]
    row = {}
    for j, name in enumerate(("audio", "sample_to_event", "event_to_display")):
        row[name + "_step_p95_ms"] = quantiles("step", (s[j] for s in steps))["step_p95_ms"]
    for count in (1, 2):
        ages = after[count]
        row[f"after_{count}_deferred"] = len(ages) if shown and "flags" in frames[0] else ""
        row[f"after_{count}_age_p50_ms"] = quantiles("age", ages)["age_p50_ms"]
    return row


def load_capture(directory):
    """Load and join once when comparing multiple song intervals from one run."""
    result, frames = read_frames(directory)
    details = {}
    software = result["expected_runtime"]["renderer"] == "Software"
    events, trace = ({}, []) if software else join_events(directory, frames, details)
    return result, frames, events, trace, details


def analyze(directory, start, end, outliers=None, *, capture=None, startup_draws=0):
    result, frames, events, trace, details = capture or load_capture(directory)
    if frames[0]["music_ns"] >= start * 10**9 or frames[-1]["music_ns"] < end * 10**9:
        raise ValueError(f"{directory.name} does not cover seconds {start} through {end}")
    config = result["expected_runtime"]
    software = config["renderer"] == "Software"
    selected = [i for i, frame in enumerate(frames)
                if frame["audio_sample_host_ns"] and start <= frame["music_ns"] // 10**9 < end]
    # DXGI can defer a draw before calling Present. A deferred attempt still
    # samples the song clock but cannot contribute an image to the display.
    accepted = [i for i in selected if not frames[i].get("flags", 0) & 32]
    paired = [i for i in accepted if events.get(i)]
    shown = [i for i in paired if events[i][1] is not None]
    if not selected:
        raise ValueError(f"{directory.name}: no mapped audio samples in the selected window")
    first = frames[selected[0]]["draw_start_host_ns"]
    last = frames[selected[-1]]["draw_return_host_ns"]
    window = [event for event in trace if first <= event[0] <= last]
    displayed = [event for event in window if event[1] is not None]
    # Display cadence belongs to the event stream. A driver event outside a
    # CPU draw interval must not be mistaken for a skipped monitor refresh.
    modes = Counter(e[2] for e in displayed)
    gaps = [b[1] - a[1] for a, b in zip(displayed, displayed[1:])]
    # OpenGL and the modern Vulkan driver path through DXGI can report
    # presents outside the CPU draw. Retain their independent event cadence.
    runtimes = {details[e[0]].runtime for e in window}
    tearing = sum(details[e[0]].tearing for e in displayed)
    link = (config["renderer"].startswith("Vulkan") and "DXGI" not in runtimes
            or config["renderer"] == "DirectX")
    if not software and (len(displayed) < 100 or (link and len(window) != len(accepted))):
        raise ValueError(f"{directory.name}: {len(window)} events for {len(accepted)} accepted draws")
    if not software and not link and len(window) != len(accepted):
        # A driver-thread event may spill across the window boundary. Check
        # the complete capture against the observed v1 event count.
        total = len(frames) + result["warmup_frames"] + startup_draws - 1
        if len(trace) != total:
            raise ValueError(f"{directory.name}: {len(trace)} driver events, expected {total}")
    if link and (len(paired) != len(accepted) or len(shown) != len(displayed)):
        raise ValueError(f"{directory.name}: ambiguous frame identity")
    overlaps = 0
    if link and "present_return_host_ns" in frames[0]:
        for i in shown:
            dt = frames[i]["present_return_host_ns"] - events[i][0]
            duration = (frames[i]["present_us"] + 1) * 1000
            # DXGI also records the call duration. The conversion from
            # Instant to host time uses a separate read after draw return.
            info = details[events[i][0]]
            if 0 <= dt <= duration:
                continue
            if info.runtime == "DXGI" and duration < dt <= duration + info.api_ns:
                overlaps += 1
            else:
                raise ValueError(f"{directory.name}: event outside present call on frame {i}")
    ages = [events[i][1] - frames[i]["audio_sample_host_ns"] for i in shown] if link else []
    steps = [frames[b]["music_ns"] - frames[a]["music_ns"] for a, b in zip(shown, shown[1:])] if link else []
    if (ages and min(ages) < 0) or (gaps and min(gaps) <= 0):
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
        visible = [i for i in indexes if i in phase]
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
    threads = ""
    ini = directory / "data/deadsync.ini"
    if software and ini.exists():
        match = re.search(r"(?m)^SoftwareRendererThreads=(\d+)$", ini.read_text(encoding="utf-8"))
        if match:
            threads = int(match[1])
    row = dict(
        case=directory.name, version=result["build"]["version"],
        build_hash=result["build"].get("hash", ""),
        exe_sha256=result["build"]["executable_sha256"],
        display_mode=config.get("display_mode", ""), width=config.get("display_width", ""),
        height=config.get("display_height", ""), refresh_millihertz=config["display_refresh_millihertz"],
        wait_override=config.get("vulkan_wait_after_present", ""),
        client_x=x, client_y=y, observe_only=position.get("observe_only", ""),
        renderer=config["renderer"], policy=config["present_mode"], software_threads=threads,
        resolved_mode=result["pacing"]["present_mode"], windows_mode=modes.most_common(1)[0][0] if modes else "",
        other_modes=len(displayed) - max(modes.values()) if modes else "",
        start_s=start, end_s=end, warmup=result.get("warmup_frames", ""), captured=len(frames),
        attempts=len(selected), deferred=len(selected) - len(accepted),
        draws_per_s=round(len(selected) / (end - start), 2),
        matched=len(paired) if not software else "", shown=len(displayed) if not software else "",
        event_count=len(window) if not software else "", tearing_allowed=tearing if displayed else "",
        overlap_only=overlaps if link and "present_return_host_ns" in frames[0] else "",
        shown_per_s=round(len(displayed) / (end - start), 2) if not software else "",
        age_change_ms=change("age_ms") if link else "", audio_change_ms=change("audio_change_ms"),
        phase_change_ms=change("phase_ms") if link else "",
        phase_100ms_peak_ms=round(max(abs(statistics.median(v) - baseline)
                                      for v in bins.values()) / 1e6, 4) if link else "",
        phase_over_1ms=sum(v > 1_000_000 for v in offsets) if link else "",
        phase_over_2ms=sum(v > 2_000_000 for v in offsets) if link else "",
        long_gaps=sum(g * config["display_refresh_millihertz"] > 1_500_000_000_000 for g in gaps)
        if gaps and not tearing else "",
    )
    row.update(quantiles("phase_abs", offsets))
    for key in ("audio_clock", "audio_sample_rate_hz", "audio_device_period_ns",
                "audio_buffer_frames", "audio_clock_fallbacks", "audio_sanity_failures",
                "audio_underruns"):
        row[key] = result["pacing"].get(key, "")
    row.update(quantiles("age", ages))
    lags = list(displayed_song_lags(frames, events, shown)) if link else []
    row["interpolated"] = len(lags) if link else ""
    row.update(quantiles("song_lag", lags))
    row.update(quantiles("sample_to_draw_return", (frames[i]["draw_return_host_ns"]
                                                   - frames[i]["audio_sample_host_ns"] for i in accepted)))
    row.update(quantiles("audio_deviation", deviations))
    row.update(quantiles("display_gap", gaps))
    motion = [abs(s - g) for s, g in zip(steps, gaps)]
    row.update(quantiles("motion_error", motion))
    row["motion_over_1ms"] = sum(m > 1e6 for m in motion) if link else ""
    row.update(motion_sources(frames, events, shown if link else []))
    row.update(order_estimate(frames, result.get("warmup_frames", 0) + startup_draws,
                              selected, trace, details))
    # Keep displayed song progression separate from timestamp irregularity.
    # A short/long display event pair can make the latter look much worse.
    period = 1_000_000_000_000 / config["display_refresh_millihertz"]
    # Multiple tearing presents can update different portions of one scan.
    # Comparing each portion with a whole refresh would invent irregularity.
    row.update(quantiles("song_step_error", (abs(s - period) for s in steps if not tearing)))
    row.update(quantiles("display_gap_error", (abs(g - period) for g in gaps if not tearing)))
    row["display_gap_over_1ms"] = sum(abs(g - period) > 1e6 for g in gaps) if gaps and not tearing else ""
    row["song_step_over_1ms"] = sum(abs(s - period) > 1e6 for s in steps) if link and not tearing else ""
    # Look for pairs that recover on the next image and their recurrence
    # in units of displayed frames, without assuming a second refresh rate.
    pairs = [j for j, (a, b) in enumerate(zip(gaps, gaps[1:]))
             if not tearing and a < period - 1e6 and b > period + 1e6]
    spacing = Counter(b - a for a, b in zip(pairs, pairs[1:]))
    row["short_long_pairs"] = len(pairs) if gaps and not tearing else ""
    row["pair_spacing_frames"], row["pair_spacing_count"] = (
        spacing.most_common(1)[0] if spacing else ("", 0 if gaps and not tearing else ""))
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
    parser.add_argument("--warmup", type=int, default=256)
    parser.add_argument("--software-threads", type=int)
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
        if len(args.names) != 1:
            parser.error("Capture needs one case name")
        if args.renderer.lower() != "software":
            if not args.presentmon.is_file():
                parser.error("Capture needs the PresentMon console executable")
            if args.software_threads is not None:
                parser.error("--software-threads requires Software")
        if not 64 <= args.warmup <= 100000:
            parser.error("--warmup must be between 64 and 100000")
        if args.vulkan_wait is not None and args.renderer.lower() != "vulkan":
            parser.error("The wait override requires native Vulkan")
        if args.client_x is not None and args.display != "Windowed":
            parser.error("--client-x requires Windowed mode")
        name = args.names[0]
        size = args.size or ((1600, 900) if args.display == "Windowed" else (1920, 1080))
        template = launch(args.exe.resolve(), name + "-setup", args.renderer, args.mode, 0,
                          100, fixture(), args.monitor, args.refresh, display=args.display, size=size,
                          warmup=args.warmup)
        run(name, args.exe.resolve(), args.renderer, args.mode, args.frames, template,
            args.monitor, args.refresh, args.presentmon.resolve(), display=args.display, size=size,
            vulkan_wait=args.vulkan_wait, client_x=args.client_x, observe_client=args.observe_client,
            warmup=args.warmup, software_threads=args.software_threads)
    rows, timeseries, outliers = [], [], []
    for name in args.names:
        row, seconds = analyze(BASE / name, args.start, args.end, outliers)
        rows.append(row)
        timeseries.extend(seconds)
        if row["renderer"] == "Software":
            print(f"{name}  {row['draws_per_s']} draws/s  p95 sample to draw return "
                  f"{row['sample_to_draw_return_p95_ms']} ms  audio change {row['audio_change_ms']} ms")
            continue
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
