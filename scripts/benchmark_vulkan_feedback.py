"""Compare v0.6.1698 Vulkan Mailbox feedback to the Windows display trace."""
import argparse
import csv
from itertools import pairwise
import os
from pathlib import Path
import re

import benchmark_drift as drift


FIELDS = """
case build_hash exe_sha256 client_x client_y refresh_millihertz resolved_mode
windows_mode other_modes start_s end_s captured attempts draws_per_s shown_per_s
long_gaps acquire_p50_ms acquire_p95_ms gpu_wait_p95_ms present_p95_ms
audio_change_ms audio_clock_fallbacks audio_sanity_failures audio_underruns
age_p50_ms motion_error_p95_ms motion_over_1ms order_shown order_age_p50_ms
order_motion_p95_ms order_motion_over_1ms order_previous_too_early
""".split()
FEEDBACK = """
domain domain_id first_pixel_count two_draw_steps order_mismatches
gap_p50_ms gap_p95_ms gap_max_ms song_step_p05_ms song_step_p95_ms
motion_p95_ms motion_over_1ms short_steps long_steps short_then_long
""".split()


def feedback_metrics(records, frames, ordered=None):
    """Use only the first-pixel-out clock. Zero is unavailable, even for a complete report."""
    stamps = {}
    for record in records:
        key = int(record["id"])
        if key in stamps:
            raise ValueError(f"Duplicate Vulkan present ID {key}")
        stamps[key] = record

    ids = [frame["submitted"] for frame in frames]
    if not ids or not ids[0] or any(b != a + 1 for a, b in pairwise(ids)):
        raise ValueError("Expected consecutive gameplay present IDs")
    if any(key not in stamps for key in ids):
        raise ValueError("Incomplete Vulkan feedback in the selected window")
    domains = {(stamps[key]["domain"], stamps[key]["domain_id"]) for key in ids}
    if len(domains) != 1:
        raise ValueError("First-pixel time domain changed")
    domain, domain_id = domains.pop()
    times = [int(stamps[key]["first_pixel_out_ns"]) for key in ids]
    outputs = [i for i, t in enumerate(times) if t > 0]
    gaps = [times[b] - times[a] for a, b in pairwise(outputs)]
    if not gaps or min(gaps) <= 0:
        raise ValueError("Need increasing first-pixel timestamps")
    steps = [frames[b]["music_ns"] - frames[a]["music_ns"] for a, b in pairwise(outputs)]
    errors = [step - gap for gap, step in zip(gaps, steps)]
    # Compare availability only where the independent order estimate passed
    # the full-capture checks in benchmark_drift. Never align the two epochs.
    mismatches = "" if ordered is None else sum(
        (t > 0) != displayed for t, displayed in zip(times, ordered, strict=True))
    return dict(
        domain=domain, domain_id=domain_id, first_pixel_count=len(outputs),
        two_draw_steps=sum(b - a == 2 for a, b in pairwise(outputs)),
        order_mismatches=mismatches,
        **{k: v for k, v in drift.quantiles("gap", gaps).items() if k in FEEDBACK},
        song_step_p05_ms=round(sorted(steps)[(len(steps) * 5 - 1) // 100] / 1e6, 4),
        song_step_p95_ms=drift.quantiles("song_step", steps)["song_step_p95_ms"],
        motion_p95_ms=drift.quantiles("motion", map(abs, errors))["motion_p95_ms"],
        motion_over_1ms=sum(abs(e) > 1_000_000 for e in errors),
        short_steps=sum(e < -1_000_000 for e in errors),
        long_steps=sum(e > 1_000_000 for e in errors),
        short_then_long=sum(a < -1_000_000 and b > 1_000_000 for a, b in pairwise(errors)),
    )


def report(directory):
    row, _ = drift.analyze(directory, 2, 14)
    if row["renderer"] != "Vulkan" or row["resolved_mode"] != "mailbox" or row["deferred"]:
        raise ValueError(f"{directory.name} requires Vulkan Mailbox without deferred draws")
    log = (directory / "data/deadsync.log").read_text(encoding="utf-8")
    flags = set(re.findall(r"benchmark swapchain flags=(\d+)", log))
    configs = set(re.findall(
        r"native-wsi swapchain mode=MAILBOX .*?requested=(\d+) actual=(\d+) "
        r"fifo_fence=false modern_present=(\w+) slots=(\d+)", log))
    if len(flags) != 1 or len(configs) != 1:
        raise ValueError(f"{directory.name} requires one logged swapchain configuration")
    requested, actual, modern, slots = configs.pop()
    metrics = dict.fromkeys(FEEDBACK, "")
    path = directory / "feedback.csv"
    if path.exists():
        result, frames = drift.read_frames(directory)
        selected = [i for i, r in enumerate(frames)
                    if r["audio_sample_host_ns"] and 2_000_000_000 <= r["music_ns"] < 14_000_000_000]
        ordered = None
        if row["order_shown"] != "":
            _, trace = drift.join_events(directory, frames)
            offset = result["warmup_frames"] - 1
            ordered = [trace[offset + i][1] is not None for i in selected]
        with path.open(newline="") as stream:
            metrics = feedback_metrics(csv.DictReader(stream), [frames[i] for i in selected], ordered)
    return dict(**{k: row[k] for k in FIELDS}, modern=modern, flags=flags.pop(),
                requested=requested, actual=actual, slots=slots,
                **{"vk_" + k: metrics[k] for k in FEEDBACK})


def capture(args):
    """Run setup separately so its initial swapchain cannot write the case's CSV."""
    name = args.cases[0]
    exe = args.exe.resolve()
    if (drift.BASE / name).exists():
        raise FileExistsError(f"Choose a fresh capture name for {name}")
    for key in ("IMAGES", "NO_FLAGS", "LEGACY", "TIMING_CSV"):
        os.environ.pop("DEADSYNC_VK_" + key, None)
    template = drift.launch(exe, name + "-setup", "Vulkan", "mailbox", 0, 100,
                            drift.fixture(), args.monitor, args.refresh)
    template = template.replace("LogLevel=Warn", "LogLevel=Info")
    os.environ["DEADSYNC_VK_IMAGES"] = str(args.images)
    if args.variant == "feedback":
        os.environ["DEADSYNC_VK_TIMING_CSV"] = str(drift.BASE / name / "feedback.csv")
    elif args.variant == "no-flags":
        os.environ["DEADSYNC_VK_NO_FLAGS"] = "1"
    elif args.variant == "legacy":
        os.environ["DEADSYNC_VK_LEGACY"] = "1"
    drift.run(name, exe, "Vulkan", "mailbox", args.frames, template,
              args.monitor, args.refresh, args.presentmon, observe_client=True)
    row = report(drift.BASE / name)
    if (int(row["requested"]) != args.images
            or (row["modern"] == "true") != (args.variant != "legacy")
            or (row["flags"] != "0") != (args.variant in ("plain", "feedback"))
            or bool(row["vk_first_pixel_count"]) != (args.variant == "feedback")):
        raise ValueError(f"{name} did not run the requested Vulkan configuration")
    return row


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cases", nargs="+", help="Case names under target/audio-present")
    parser.add_argument("--output", type=Path, default=drift.BASE / "vulkan-feedback.csv")
    parser.add_argument("--exe", type=Path, help="Capture one case with the patched v0.6.1698 executable")
    parser.add_argument("--variant", choices=("feedback", "plain", "no-flags", "legacy"))
    parser.add_argument("--images", type=int, choices=(2, 3))
    parser.add_argument("--frames", type=int)
    parser.add_argument("--monitor", default=r"\\.\DISPLAY1")
    parser.add_argument("--refresh", type=int, default=240000)
    parser.add_argument("--presentmon", type=Path, default=drift.ROOT / "target/PresentMon-2.6.1-x64.exe")
    args = parser.parse_args()
    if any(not re.fullmatch(r"[a-zA-Z0-9_-]+", n) for n in args.cases):
        parser.error("Use case names containing letters, digits, underscores or dashes")
    if args.exe:
        if len(args.cases) != 1 or not args.variant or not args.images or not args.frames:
            parser.error("Capture requires one case name, --variant, --images and --frames")
        if not args.presentmon.is_file():
            parser.error("Capture requires PresentMon")
        rows = [capture(args)]
    elif args.variant or args.images or args.frames:
        parser.error("Capture requires --exe")
    else:
        rows = [report(drift.BASE / name) for name in args.cases]
    drift.write_csv(args.output, rows)


if __name__ == "__main__":
    main()
