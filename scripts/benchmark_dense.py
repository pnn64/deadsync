"""Measure uncapped Windows gameplay on a dense chart with and without moving visuals."""
import argparse
from functools import partial
import hashlib
from itertools import pairwise
import json
from pathlib import Path
import re
import statistics
import subprocess
import wave

import benchmark_drift as drift
from benchmark_present import BASE, ROOT, digest, launch, quantiles


# 32nd-note stream with one held outside panel, jumps and mines.
MEASURE = """2000
0010
0100
0001
0110
0001
0100
00M1
0010
0100
0001
0110
0001
0100
3010
100M
0002
0100
0010
1000
0110
1000
0010
1M00
0100
0010
1000
0110
1000
0010
0103
M001"""

# Distinct positions and lengths exercise translucent animated foreground actors.
FOREGROUND = """local scene = Def.ActorFrame {}
for i=0,47 do
    local x = SCREEN_WIDTH * (i + 0.5) / 48
    local y = SCREEN_HEIGHT * ((i * 13) % 48) / 48
    scene[#scene+1] = Def.Quad {
        OnCommand = function(self)
            self:xy(x,y):zoomto(4+i%6,18+3*(i%13)):diffuse(0.3,0.9,1,0.42)
            self:linear(12):xy(SCREEN_WIDTH-x,SCREEN_HEIGHT-y):rotationz(360)
            self:diffusealpha(0)
        end
    }
end
return scene
"""


def fixture():
    folder = BASE / "dense-fixture"
    folder.mkdir(parents=True, exist_ok=True)
    clip = folder / "motion.mp4"
    if not clip.exists():
        temp = folder / "motion.partial.mp4"
        subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i",
                        "testsrc2=size=1280x720:rate=60:duration=16", "-an",
                        "-c:v", "libx264", "-threads", "4", "-preset", "veryfast",
                        "-profile:v", "baseline", "-pix_fmt", "yuv420p", "-g", "60",
                        "-crf", "22", "-movflags", "+faststart", temp], check=True)
        temp.replace(clip)
    still = folder / "still.png"
    if not still.exists():
        subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i",
                        "color=c=0x18202c:size=1280x720", "-frames:v", "1", still], check=True)
    silence = folder / "silence.wav"
    if not silence.exists():
        with wave.open(str(silence), "wb") as stream:
            stream.setparams((2, 2, 48000, 0, "NONE", "NONE"))
            stream.writeframes(bytes(48000 * 4 * 100))
    (folder / "motion.lua").write_bytes(FOREGROUND.encode())
    # No measure can be reduced since every 32nd row is occupied.
    notes = "\n,\n".join([MEASURE] * 72)
    chart_hash = hashlib.sha1((notes + "0.000=180.000").encode()).hexdigest()[:16]
    simfile = folder / "dense.sm"
    simfile.write_bytes((
        "#TITLE:Dense pacing;\n#ARTIST:Benchmark;\n#MUSIC:silence.wav;\n"
        "#OFFSET:0.000;\n#BPMS:0.000=180.000;\n#BACKGROUND:still.png;\n"
        "#BGCHANGES:0.000=motion.mp4=1.000=0=0=0,36.000=still.png=1.000=0=0=0;\n"
        "#FGCHANGES:0.000=motion.lua=1.000=0=0=0=StretchNoLoop====;\n"
        "#NOTES:dance-single::Challenge:20:0,0,0,0,0:\n" + notes + "\n;\n"
    ).encode())
    return (simfile, silence), chart_hash


FIELDS = """
case version build_hash exe_sha256 display_mode width height refresh_millihertz client_x client_y
renderer policy resolved_mode windows_mode other_modes start_s end_s warmup captured attempts
draws_per_s shown_per_s long_gaps tearing_allowed display_gap_p999_ms display_gap_over_1ms
sample_to_draw_return_p999_ms audio_change_ms audio_deviation_p95_ms audio_clock
audio_underruns audio_clock_fallbacks audio_sanity_failures order_previous_too_early
""".split()


def startup_count(result, frames, trace):
    """Song Lua can draw during loading, before the declared warmup."""
    warmup = result["warmup_frames"]
    first = frames[0].get("submitted", 0)
    if first:
        if first <= warmup or any(r["submitted"] != first + i for i, r in enumerate(frames)):
            raise ValueError("Unexpected gameplay present IDs")
        return first - warmup - 1, "id"
    # Older builds without IDs: only the last possible consecutive sequence
    # could fit if shifting one earlier violates causality. order_estimate also
    # checks every inter-event duration, swapchain, deferred draw and draw start.
    extra = len(trace) - len(frames) - warmup + 1
    if extra < 0:
        raise ValueError("Incomplete present sequence")
    return extra, "count"


def motion(row):
    """Keep the Windows event-order estimate distinct from matched events."""
    if row["age_p50_ms"] != "":
        return dict(method="draw", outputs=row["shown"], age_ms=row["age_p50_ms"],
                    error_p95_ms=row["motion_error_p95_ms"], error_p999_ms=row["motion_error_p999_ms"],
                    over_1ms=row["motion_over_1ms"])
    if row["order_shown"] != "":
        return dict(method="order", outputs=row["order_shown"], age_ms=row["order_age_p50_ms"],
                    error_p95_ms=row["order_motion_p95_ms"], error_p999_ms=row["order_motion_p999_ms"],
                    over_1ms=row["order_motion_over_1ms"])
    return dict(method="unpaired", outputs="", age_ms="", error_p95_ms="", error_p999_ms="", over_1ms="")


def step_metrics(frames, outputs):
    """Relate a long song advance to blocking calls between its two audio samples."""
    if not outputs:
        return dict(over_2ms="", over_3ms="", long_steps_over_2ms="", long_with_present_over_2ms="")
    errors = []
    blocked = 0
    for (a, ta), (b, tb) in pairwise(outputs):
        error = (frames[b]["music_ns"] - frames[a]["music_ns"]) - (tb - ta)
        errors.append(error)
        if error > 2_000_000 and any(frames[i]["present_us"] > 2000 for i in range(a, b)):
            blocked += 1
    return dict(over_2ms=sum(abs(e) > 2_000_000 for e in errors),
                over_3ms=sum(abs(e) > 3_000_000 for e in errors),
                long_steps_over_2ms=sum(e > 2_000_000 for e in errors),
                long_with_present_over_2ms=blocked)


def upload_metrics(frames, selected, outputs):
    # Frame phase timing includes all assets queued for this draw.
    result = dict(vertices_median="", uploads_over_100us="", uploads_over_1ms="",
                  upload_p99_ms="", upload_max_ms="", output_upload_pairs="", over_1ms_with_upload="")
    if "asset_upload_us" not in frames[0] or "vertices" not in frames[0]:
        return result
    times = [frames[i]["asset_upload_us"] for i in selected]
    q = quantiles("upload", (t * 1000 for t in times))
    result.update(vertices_median=statistics.median(frames[i]["vertices"] for i in selected),
                  uploads_over_100us=sum(t > 100 for t in times), uploads_over_1ms=sum(t > 1000 for t in times),
                  upload_p99_ms=q["upload_p99_ms"], upload_max_ms=q["upload_max_ms"])
    if outputs:
        errors = [abs((tb - ta) - (frames[b]["music_ns"] - frames[a]["music_ns"]))
                  for (a, ta), (b, tb) in pairwise(outputs)
                  if max(frames[a]["asset_upload_us"], frames[b]["asset_upload_us"]) > 100]
        result.update(output_upload_pairs=len(errors), over_1ms_with_upload=sum(e > 1e6 for e in errors))
    return result


def report(directory, *, capture=None):
    capture = capture or drift.load_capture(directory)
    result, frames, events, trace, _ = capture
    extra, source = startup_count(result, frames, trace)
    log = (directory / "data/deadsync.log").read_text(encoding="utf-8")
    case = json.loads((directory / "case.json").read_bytes())
    folder = Path(case["simfile"]).parent
    if digest(Path(case["simfile"])) != case["simfile_sha256"]:
        raise ValueError("Changed simfile")
    video_hash = digest(folder / "motion.mp4")
    lua_hash = digest(folder / "motion.lua")
    layers = re.findall(r"Compiled gameplay lua for 'Dense pacing'.*?overlays=(\d+)", log)
    rows = []
    for section, start in (("effects", 2), ("static", 14)):
        end = start + 8
        row, _ = drift.analyze(directory, start, end, capture=capture, startup_draws=extra)
        stats = motion(row)
        selected = [i for i, f in enumerate(frames)
                    if f["audio_sample_host_ns"] and start <= f["music_ns"] // 10**9 < end]
        prefix = extra + result["warmup_frames"] - 1
        outputs = []
        if stats["method"] != "unpaired":
            for i in selected:
                event = events[i] if stats["method"] == "draw" else trace[prefix + i]
                if event[1] is not None:
                    outputs.append((i, event[1]))
            if len(outputs) != stats["outputs"]:
                raise ValueError("Inconsistent output count")
        samples = [frames[i]["audio_sample_host_ns"] for i in selected]
        gaps = quantiles("sample_gap", (b - a for a, b in pairwise(samples)))
        rows.append(dict(**{k: row[k] for k in FIELDS}, section=section, startup_draws=extra,
                         startup_source=source, **stats, **step_metrics(frames, outputs),
                         sample_gap_p999_ms=gaps["sample_gap_p999_ms"],
                         **upload_metrics(frames, selected, outputs), overlays=layers[-1] if layers else "",
                         simfile_sha256=case["simfile_sha256"], video_sha256=video_hash, lua_sha256=lua_hash))
    return rows


def capture(args, *, recorder=None):
    exe = args.exe.resolve()
    name = args.names[0]
    if (BASE / name).exists():
        raise FileExistsError(f"Choose a fresh name for {name}")
    template = launch(exe, name + "-setup", args.renderer, "mailbox", 0, 100,
                      drift.fixture(), args.monitor, args.refresh)
    template = template.replace("LogLevel=Warn", "LogLevel=Info")
    files, chart_hash = fixture()
    size = (1600, 900) if args.display == "Windowed" else (1920, 1080)
    if recorder is None:
        recorder = partial(drift.capture, args.presentmon, observe_client=args.presentmon is not None)
    launch(exe, name, args.renderer, "mailbox", 0, args.frames, files, args.monitor,
           args.refresh, template, recorder,
           display=args.display, size=size, chart_hash=chart_hash)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("names", nargs="+", help="Case names under target/audio-present")
    parser.add_argument("--exe", type=Path, help="Capture a new case with this instrumented build")
    parser.add_argument("--renderer", default="Vulkan")
    parser.add_argument("--display", choices=("Windowed", "Borderless", "Exclusive"), default="Windowed")
    parser.add_argument("--frames", type=int)
    parser.add_argument("--monitor", default=r"\\.\DISPLAY1")
    parser.add_argument("--refresh", type=int, default=240000)
    parser.add_argument("--presentmon", type=Path, default=ROOT / "target/PresentMon-2.6.1-x64.exe")
    parser.add_argument("--output", type=Path, default=BASE / "dense.csv")
    args = parser.parse_args()
    if any(not re.fullmatch(r"[a-zA-Z0-9_-]+", n) for n in args.names):
        parser.error("Use case names containing letters, digits, underscores or dashes")
    if args.exe:
        if len(args.names) != 1 or not args.frames or not args.presentmon.is_file():
            parser.error("Capture requires one case name, --frames and PresentMon")
        capture(args)
    elif args.frames:
        parser.error("Capture requires --exe")
    rows = []
    for name in args.names:
        for row in report(BASE / name):
            print(name, row["section"], row["method"], row["draws_per_s"], row["error_p95_ms"],
                  row["error_p999_ms"], row["over_1ms"], flush=True)
            rows.append(row)
    drift.write_csv(args.output, rows)


if __name__ == "__main__":
    main()
