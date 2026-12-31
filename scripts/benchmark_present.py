"""Reproduce the Windows gameplay audio-to-present trace using --perf-case."""
import argparse
import csv
import hashlib
from itertools import pairwise
import json
import os
from pathlib import Path
import re
import statistics
import subprocess
import wave

ROOT = Path(__file__).resolve().parents[1]
BASE = ROOT / "target" / "audio-present"
CASES = [
    ("OpenGL", "mailbox", 24000),
    ("Vulkan", "mailbox", 23000),
    ("Vulkan", "immediate", 25000),
    ("DirectX", "mailbox", 12000),
]


def fixture():
    # 180 BPM, 16ths, jumps and a hold every other measure. No song assets.
    BASE.mkdir(parents=True, exist_ok=True)
    silence = BASE / "silence.wav"
    with wave.open(str(silence), "wb") as stream:
        stream.setparams((2, 2, 48000, 0, "NONE", "NONE"))
        stream.writeframes(bytes(48000 * 4 * 90))
    notes = ["1000", "0100", "0010", "0001", "0100", "1000", "0010", "0001",
             "1100", "0001", "0010", "0100", "1000", "0010", "0100", "0001"]
    holds = ["2000", "0100", "0010", "0001", "0100", "0010", "0001", "0100",
             "3010", "0001", "1000", "0010", "0100", "0001", "0010", "1000"]
    rows = "\n,\n".join("\n".join(m) for m in [notes, holds] * 30)
    simfile = BASE / "pacing.sm"
    simfile.write_bytes((
        "#TITLE:Frame pacing;\n#ARTIST:Benchmark;\n#MUSIC:silence.wav;\n"
        "#OFFSET:0.000;\n#BPMS:0.000=180.000;\n"
        "#NOTES:dance-single::Challenge:14:0,0,0,0,0:\n" + rows + "\n;\n"
    ).encode())
    return simfile, silence


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def launch(exe, name, renderer, mode, cap, count, files, monitor, refresh, template=None,
           capture=None, *, display="Windowed", size=(1600, 900), vulkan_wait=None,
           warmup=256, software_threads=None, chart_hash="3baa5d6dd4127e16"):
    simfile, silence = files
    directory = BASE / name
    dest = directory / "results"
    if (dest / "result.json").exists():
        raise FileExistsError(f"Choose a fresh run label. {dest} already has results.")
    data = directory / "data"
    data.mkdir(parents=True, exist_ok=True)
    config = data / "deadsync.ini"
    if software_threads is not None and (renderer.lower() != "software" or template is None):
        raise ValueError("Software threads require a canonical Software configuration")
    width, height = size
    windowed = int(display == "Windowed")
    fullscreen = "Exclusive" if windowed else display
    if template is not None:
        settings = template
        for key, value in (("VideoRenderer", renderer), ("MaxFps", cap), ("PresentModePolicy", mode),
                           ("Windowed", windowed), ("FullscreenType", fullscreen),
                           ("DisplayWidth", width), ("DisplayHeight", height)):
            settings = re.sub(rf"(?m)^{key}=[^\r\n]*", f"{key}={value}", settings)
        if software_threads is not None:
            settings, changed = re.subn(r"(?m)^SoftwareRendererThreads=[^\r\n]*",
                                        f"SoftwareRendererThreads={software_threads}", settings)
            if changed != 1:
                raise ValueError("Expected one SoftwareRendererThreads entry in the template")
        config.write_bytes(settings.encode())
    elif not config.exists():
        config.write_text(
            f"[Options]\nWindowed={windowed}\nFullscreenType={fullscreen}\n"
            f"DisplayWidth={width}\nDisplayHeight={height}\n"
            "DisplayAspectRatio=1.7777778\nVsync=0\nMasterVolume=0\nLogToFile=1\n"
            f"VideoRenderer={renderer}\nMaxFps={cap}\nPresentModePolicy={mode}\n",
            encoding="utf-8",
        )
    manifest = dict(
        schema=1, name=name, data_dir="data", artifact_dir="results",
        config_sha256=digest(config), simfile=str(simfile), simfile_sha256=digest(simfile),
        music_sha256=digest(silence), play_style="single", player_side="p1",
        joined=[True, False], chart_difficulties=["Challenge"] * 2,
        chart_hashes=[chart_hash] * 2, music_rate=1.0, autoplay=True,
        warmup_frames=warmup, measured_frames=count,
        expected_runtime=dict(
            renderer=renderer, vsync=False, max_fps=cap, present_mode=mode,
            display_mode=display, display_monitor=0, display_name=monitor,
            display_width=width, display_height=height, display_refresh_millihertz=refresh,
            audio_device_index=None, audio_output_mode="Auto", audio_sample_rate_hz=None,
            audio_backend="wasapi-shared", audio_fallback_from_native=False,
        ),
    )
    if vulkan_wait is not None:
        manifest["expected_runtime"]["vulkan_wait_after_present"] = vulkan_wait
    path = directory / "case.json"
    path.write_text(json.dumps(manifest, indent=2), encoding="utf-8")
    print(name, flush=True)
    env = os.environ.copy()
    env.pop("DEADSYNC_CASE_SCREENSHOT", None)
    for attempt in range(2):
        command = [exe, "--perf-case", path]
        if capture is None:
            subprocess.run(command, env=env, check=True, timeout=120)
        else:
            capture(command, env, directory)
        if (dest / "result.json").is_file():
            return config.read_bytes().decode()
        if attempt or template is not None or digest(config) == manifest["config_sha256"]:
            raise RuntimeError(f"No validated report. See {data / 'deadsync.log'}")
        # First startup expands the minimal INI into canonical form.
        manifest["config_sha256"] = digest(config)
        path.write_text(json.dumps(manifest, indent=2), encoding="utf-8")


def quantiles(name, values):
    ordered = sorted(values)
    return {
        f"{name}_{label}_ms": round(ordered[(len(ordered) * q - 1) // 1000] / 1e6, 4)
        if ordered else ""
        for label, q in [("p50", 500), ("p95", 950), ("p99", 990),
                         ("p999", 999), ("max", 1000)]
    }


def summarize(name, stalls):
    directory = BASE / name / "results"
    result = json.loads((directory / "result.json").read_bytes())
    with (directory / "frames.csv").open(newline="") as stream:
        rows = [{k: int(v) for k, v in row.items()} for row in csv.DictReader(stream)]
    if not rows or len(rows) != result["measured_frames"] or "audio_sample_host_ns" not in rows[0]:
        raise ValueError(f"{name} needs a complete, instrumented trace")
    # Keep slow calls even in lead-in, where a brief stall can be invisible
    # in both the gameplay percentiles and the whole-run mean.
    for i, row in enumerate(rows):
        if row["present_us"] < 10000 or not row["present_return_host_ns"]:
            continue
        following = rows[i + 1] if i + 1 < len(rows) else None
        recovery = next((rows[j] for j in range(i + 1, len(rows))
                         if abs(rows[j]["display_error_us"]) < 1000), None)
        stalls.append(dict(
            case=name, frame=i, song_s=round(row["music_ns"] / 1e9, 5),
            present_ms=row["present_us"] / 1000, draw_ms=row["draw_us"] / 1000,
            next_display_error_ms=following["display_error_us"] / 1000 if following else "",
            recovery_ms=round((recovery["audio_sample_host_ns"] - following["audio_sample_host_ns"])
                              / 1e6, 4) if recovery else "",
        ))
    # Compare identical song time on every backend. Include the first note.
    if rows[0]["music_ns"] >= 0 or rows[-1]["music_ns"] < 7_000_000_000:
        raise ValueError(f"{name} does not cover seconds 0 to 7. Adjust the frame count.")
    window = [r for r in rows if 0 <= r["music_ns"] < 7_000_000_000 and r["audio_sample_host_ns"]]
    deferred = sum(bool(r["flags"] & 32) for r in window)
    frames = [r for r in window if r["present_return_host_ns"] and not r["flags"] & 32]
    if len(frames) < 2:
        raise ValueError(f"No usable present interval in {name}")
    for r in frames:
        if not (r["audio_sample_host_ns"] <= r["draw_start_host_ns"]
                <= r["present_return_host_ns"] <= r["draw_return_host_ns"]):
            raise ValueError(f"Unordered timestamps in {name} frame {r['frame']}")
    # A Vulkan poll can report a previous submission repeatedly, or skip
    # IDs. Match only explicitly observed IDs. Never infer a display time.
    completed = {}
    for r in rows:
        if r["completed"] and r["completion_host_ns"]:
            completed.setdefault(r["completed"], r["completion_host_ns"])
    observed = [completed[r["submitted"]] - r["audio_sample_host_ns"] for r in frames
                if r["submitted"] in completed]
    if observed and min(observed) < 0:
        raise ValueError(f"Completion before matching audio sample in {name}")
    runtime = result["expected_runtime"]
    gaps = [b["present_return_host_ns"] - a["present_return_host_ns"] for a, b in pairwise(frames)]
    peak = max(rows, key=lambda r: r["present_us"])
    summary = dict(
        case=name, version=result["build"]["version"], revision=result["build"]["hash"],
        executable_sha256=result["build"]["executable_sha256"],
        renderer=runtime["renderer"], policy=runtime["present_mode"], max_fps=runtime["max_fps"],
        trace_frames=len(rows), attempts=len(window), accepted=len(frames), deferred=deferred,
        missing_present=len(window) - len(frames) - deferred, observed_completions=len(observed),
        accepted_per_s=round(len(frames) / 7, 2),
        gaps_over_1_5_refresh=sum(g * runtime["display_refresh_millihertz"] > 1_500_000_000_000 for g in gaps),
        trace_peak_present_ms=peak["present_us"] / 1000,
        trace_peak_at_song_s=round(peak["music_ns"] / 1e9, 4),
    )
    for key in ("draw_start", "present_return", "draw_return"):
        summary.update(quantiles(key, (r[key + "_host_ns"] - r["audio_sample_host_ns"] for r in frames)))
    summary.update(quantiles("completion_observed", observed))
    summary.update(quantiles("present_gap", gaps))
    summary.update(quantiles("display_error_abs", (abs(r["display_error_us"]) * 1000 for r in frames)))
    return summary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", type=Path, default=ROOT / "target/release/deadsync.exe")
    parser.add_argument("--label", required=True, help="unique build or run label")
    parser.add_argument("--monitor", default=r"\\.\DISPLAY1")
    parser.add_argument("--refresh", type=int, default=240000, help="monitor refresh in millihertz")
    parser.add_argument("--report-only", action="store_true")
    parser.add_argument("--vulkan-checks", action="store_true",
                        help="also check a longer run and a 240 FPS cap in Vulkan Immediate")
    args = parser.parse_args()
    if not re.fullmatch(r"[a-zA-Z0-9_-]+", args.label):
        parser.error("Use letters, digits, underscores and dashes for the run label")
    if not args.report_only:
        files = fixture()
        template = launch(args.exe.resolve(), args.label + "-setup", "Vulkan", "mailbox", 0,
                          100, files, args.monitor, args.refresh)
    summaries, stalls = [], []
    for i in range(3):
        for renderer, mode, count in CASES[i:] + CASES[:i]:
            name = f"{args.label}-{i+1}-{renderer}-{mode}"
            if not args.report_only:
                launch(args.exe.resolve(), name, renderer, mode, 0, count, files,
                       args.monitor, args.refresh, template)
            summaries.append(summarize(name, stalls))
    main_runs = summaries.copy()
    if args.vulkan_checks:
        for suffix, cap, count in [("long", 0, 68000), ("240", 240, 6200)]:
            name = f"{args.label}-{suffix}-Vulkan-immediate"
            if not args.report_only:
                launch(args.exe.resolve(), name, "Vulkan", "immediate", cap, count, files,
                       args.monitor, args.refresh, template)
            summaries.append(summarize(name, stalls))
    if len({s["executable_sha256"] for s in summaries}) != 1:
        raise ValueError("Mixed executables within one benchmark label")
    output = BASE / f"{args.label}-summary.csv"
    with output.open("w", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=summaries[0], lineterminator="\n")
        writer.writeheader()
        writer.writerows(summaries)
    print(output)
    if stalls:
        output = BASE / f"{args.label}-stalls.csv"
        with output.open("w", newline="") as stream:
            writer = csv.DictWriter(stream, fieldnames=stalls[0], lineterminator="\n")
            writer.writeheader()
            writer.writerows(stalls)
        print(output)
    print("Audio sample to present return (ms), median across runs")
    print("Renderer  Policy       p50     p95     p99   p99.9")
    for renderer, mode, _ in CASES:
        group = [s for s in main_runs if s["renderer"] == renderer and s["policy"] == mode]
        values = [statistics.median(s[f"present_return_{q}_ms"] for s in group)
                  for q in ["p50", "p95", "p99", "p999"]]
        print(f"{renderer:9} {mode:10}", *(f"{v:7.4f}" for v in values))


if __name__ == "__main__":
    main()
