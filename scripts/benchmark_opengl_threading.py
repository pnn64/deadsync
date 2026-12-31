"""Compare uncapped Windows OpenGL presentation on the window thread and a driver worker."""
import argparse
from collections import defaultdict
import csv
from itertools import pairwise
import json
import os
from pathlib import Path
import re
from statistics import median

import benchmark_dense as dense
import benchmark_drift as drift
import benchmark_opengl_schedule as schedule
import benchmark_opengl_worker as worker


def presentation_events(events, staged):
    """Isolate a measured NVIDIA transfer pattern without dropping presentation signals."""
    if not staged:
        return events
    result = []
    extras = 0
    i = 0
    while i < len(events):
        event = events[i]
        # A regular presentation signal is between start (88) and blit (166).
        # On this driver PBO updates add one signal per plane after a present.
        if event["id"] == 230 and result and result[-1]["id"] == 184:
            batch = events[i:i + 4]
            if ([e["id"] for e in batch] != [230, 230, 230, 90]
                    or any(e["tid"] != result[-1]["tid"] or e["window_tid"] != result[-1]["window_tid"]
                           for e in batch)
                    or any(b["qpc"] < a["qpc"] for a, b in pairwise([result[-1], *batch]))):
                raise ValueError("Unexpected transfer signal sequence")
            extras += 1
            i += 3
            continue
        result.append(event)
        i += 1
    if extras != staged:
        raise ValueError("Transfer count disagrees with staged video updates")
    return result


def presenter(events, swaps, trace, mode):
    """Check all three streams, including dropped images, before joining by ordinal."""
    worker.timeline(events, len(swaps), require_worker=False)
    separate = events[0]["tid"] != events[0]["window_tid"]
    if mode != "auto" and (mode not in ("on", "off") or (mode == "on") != separate):
        raise ValueError("Presenter thread disagrees with requested threaded optimization")
    # PresentMon v1 has no row for the first present. In this WGL path its
    # timestamps fall between the driver's signal and blit for each later image.
    if len(trace) != len(swaps) - 1:
        raise ValueError("Incomplete PresentMon sequence")
    signals = [e["qpc"] for e in events if e["id"] == 230]
    blits = [e["qpc"] for e in events if e["id"] == 166]
    for i, (stamp, _, _) in enumerate(trace, 1):
        swap = swaps[i]
        hz = swap["hz"]
        if not signals[i] * 10**9 // hz < stamp < blits[i] * 10**9 // hz:
            raise ValueError("PresentMon timestamp outside driver interval")
        if not separate and not swap["start"] * 10**9 // hz <= stamp <= swap["end"] * 10**9 // hz:
            raise ValueError("Window-thread event outside swap")
    return "worker" if separate else "window"


def phase_stats(images):
    """Separate sample age from fluctuations in the song position of displayed images."""
    bins = defaultdict(list)
    for song, sample, present, shown in images:
        if not sample <= present <= shown:
            raise ValueError("Inconsistent image timing")
        bins[song // 100_000_000].append(shown - song)
    if not images:
        raise ValueError("No displayed frames")
    center = median(shown - song for song, _, _, shown in images)
    return dict(sample_to_event_ms=round(median(p - a for _, a, p, _ in images) / 1e6, 4),
                event_to_display_ms=round(median(t - p for _, _, p, t in images) / 1e6, 4),
                phase_bins=len(bins),
                phase_peak_ms=round(max(abs(median(b) - center) for b in bins.values()) / 1e6, 4))


def timing_trend(frames, trace, start, end):
    """Measure sustained changes independently of successive-image jitter."""
    audio = defaultdict(list)
    display = defaultdict(list)
    age = defaultdict(list)
    for frame in frames:
        second = frame["music_ns"] // 10**9
        if not start <= second < end:
            continue
        host = frame["audio_sample_host_ns"]
        if not host:
            raise ValueError("Missing clock sample")
        audio[second].append(frame["music_ns"] - host)
        shown = trace[frame["submitted"] - 2][1]
        if shown is not None:
            display[second].append(shown - frame["music_ns"])
            age[second].append(shown - host)
    if len(display) != end - start or end - start < 6:
        raise ValueError("Missing display second")

    def seconds(groups):
        return [median(groups[k]) for k in range(start, end)]

    def change(values):
        return round((median(values[-3:]) - median(values[:3])) / 1e6, 4)

    phase = seconds(display)
    return dict(trend_start_s=start, trend_end_s=end, audio_trend_ms=change(seconds(audio)),
                age_trend_ms=change(seconds(age)), phase_trend_ms=change(phase),
                phase_range_ms=round((max(phase) - min(phase)) / 1e6, 4))


def report(directory):
    options = json.loads((directory / "threading.json").read_bytes())
    mode = options["mode"]
    capture = drift.load_capture(directory)
    result, frames, _, trace, _ = capture
    config, pacing = result["expected_runtime"], result["pacing"]
    if (config["renderer"] != "OpenGL" or config["present_mode"] != "mailbox"
            or pacing["present_mode"] != "immediate"):
        raise ValueError("Requires OpenGL Mailbox resolved to Immediate")
    status = (directory / "worker.log").read_text()
    if "capture=0 reader=0 stop=0 lost=0 buffersLost=0 " not in status:
        raise ValueError("Incomplete graphics trace")
    swaps = worker.records(directory / "schedule.csv")
    samples = schedule.join(frames, swaps)
    if len(swaps) != frames[-1]["submitted"] or int((directory / "frequency.txt").read_text()) != swaps[0]["hz"]:
        raise ValueError("Inconsistent submission count or QPC frequency")
    upload_stats = dict(video_upload="", yuv_updates="", staged_updates="", rgba_updates="")
    staged = 0
    if options.get("video_upload"):
        yuv, staged, rgba = json.loads((directory / "schedule.video").read_text())
        if not 0 <= staged <= yuv or not yuv or ("pbo" in options["video_upload"]) != bool(staged):
            raise ValueError("Missing or unexpected video staging activity")
        upload_stats = dict(video_upload=options["video_upload"], yuv_updates=yuv,
                            staged_updates=staged, rgba_updates=rgba)
    events = presentation_events(worker.records(directory / "worker.csv"), staged)
    thread = presenter(events, swaps, trace, mode)
    focus = None
    if (directory / "focus.csv").exists():
        with (directory / "focus.csv").open(newline="") as stream:
            focus = [tuple(map(int, row)) for row in csv.reader(stream)]
    rows = []
    sections = dense.report(directory, capture=capture)
    if any(row["method"] != "order" or row["overlays"] != "48" for row in sections):
        raise ValueError("Expected complete order estimate and dense fixture")
    trend = timing_trend(frames, trace, 2, 62 if frames[-1]["music_ns"] >= 62e9 else 22)
    for row in sections:
        indices = [i for i, f in enumerate(frames)
                   if row["start_s"] <= f["music_ns"] // 10**9 < row["end_s"]]
        selected = [samples[i] for i in indices]
        images = []
        for i in indices:
            frame = frames[i]
            event, shown, _ = trace[frame["submitted"] - 2]
            if shown is not None:
                images.append((frame["music_ns"], frame["audio_sample_host_ns"], event, shown))
        if len(images) != row["outputs"] or len(images) < 2:
            raise ValueError("Inconsistent number of displayed images")
        checks = [r for r in focus or [] if selected[0]["start_ns"] <= r[0] <= selected[-1]["end_ns"]]
        durations = [s["end_ns"] - s["start_ns"] for s in selected]
        uploads = [frames[i]["asset_upload_us"] for i in indices]
        stamps = [frames[i]["audio_sample_host_ns"] for i in indices]
        gaps = [b - a for a, b in pairwise(stamps)]
        if not stamps[0] or min(gaps) <= 0:
            raise ValueError("Missing or unordered audio samples")
        phase = phase_stats(images)
        if phase["phase_bins"] != (row["end_s"] - row["start_s"]) * 10:
            raise ValueError("Missing 100 ms phase window")
        fields = """case build_hash exe_sha256 simfile_sha256 display_mode refresh_millihertz windows_mode
                    other_modes section start_s end_s captured audio_underruns audio_clock_fallbacks
                    audio_sanity_failures audio_change_ms draws_per_s long_gaps display_gap_over_1ms
                    method outputs age_ms error_p95_ms error_p999_ms over_1ms over_2ms over_3ms
                    long_steps_over_2ms long_with_present_over_2ms""".split()
        rows.append(dict(**{k: row[k] for k in fields}, threading=mode, presenter=thread,
                         vsync=config["vsync"], max_fps=config["max_fps"], resolved_mode=pacing["present_mode"],
                         wgl_interval=swaps[0]["interval"], presents=len(swaps), swaps=len(selected),
                         checks=len(checks) if focus is not None else "",
                         foreground=sum(r[1] for r in checks) if checks else "",
                         visible_nine=sum(r[2] == 9 for r in checks) if checks else "",
                         user_request=sum(bool(s["reasons"] & 64) for s in selected),
                         swaps_over_2ms=sum(t > 2_000_000 for t in durations),
                         swaps_over_3ms=sum(t > 3_000_000 for t in durations),
                         max_swap_ms=round(max(durations) / 1e6, 4),
                         display_median_ms=round(median(b[3] - a[3] for a, b in pairwise(images)) / 1e6, 4),
                         cpu_mask=options.get("cpu_mask") or "", upload_max_ms=max(uploads) / 1000,
                         uploads_over_1ms=sum(t > 1000 for t in uploads),
                         sample_gaps_over_2ms=sum(t > 2_000_000 for t in gaps),
                         gaps_with_upload_over_1ms=sum(g > 2_000_000 and u > 1000 for g, u in zip(gaps, uploads)),
                         sample_gap_max_ms=round(max(gaps) / 1e6, 4), **phase, **upload_stats, **trend))
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("names", nargs="+", help="Case names under target/audio-present")
    parser.add_argument("--output", type=Path, default=drift.BASE / "opengl-threading.csv")
    parser.add_argument("--exe", type=Path, help="Record a fresh case with the Windows schedule patch")
    parser.add_argument("--threading", choices=("on", "off", "auto"),
                        help="Label the selected driver setting without changing it.")
    parser.add_argument("--cpu-mask", type=lambda v: int(v, 0), help="Optional Windows game CPU affinity mask")
    parser.add_argument("--video-upload", choices=("control", "ring", "pbo", "pbo-ring"),
                        help="Test the video upload experiment build")
    parser.add_argument("--reader", type=Path, default=drift.BASE / "glworker.exe")
    parser.add_argument("--presentmon", type=Path, default=drift.ROOT / "target/PresentMon-2.6.1-x64.exe")
    parser.add_argument("--frames", type=int, default=40500)
    parser.add_argument("--monitor", default=r"\\.\DISPLAY1")
    parser.add_argument("--refresh", type=int, default=240000)
    args = parser.parse_args()
    if any(not re.fullmatch(r"[a-zA-Z0-9_-]+", n) for n in args.names):
        parser.error("Use case names containing letters, digits, underscores or dashes")
    if args.exe:
        if (len(args.names) != 1 or args.frames < 1 or not args.threading
                or not args.reader.is_file() or not args.presentmon.is_file()):
            parser.error("Capture needs one case, --threading, a positive draw count, reader and PresentMon")
        args.cycles = False
        os.environ["DEADSYNC_GL_VIDEO"] = args.video_upload or "control"
        worker.capture(args, presentmon=args.presentmon, cpu_mask=args.cpu_mask)
        options = dict(mode=args.threading, cpu_mask=args.cpu_mask, video_upload=args.video_upload)
        (drift.BASE / args.names[0] / "threading.json").write_text(json.dumps(options))
    elif args.threading or args.cpu_mask is not None or args.video_upload:
        parser.error("Capture settings require --exe")
    rows = [r for name in args.names for r in report(drift.BASE / name)]
    drift.write_csv(args.output, rows)


if __name__ == "__main__":
    main()
