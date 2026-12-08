"""A/B the shipping-path --perf-case with exact, uncapped frame samples."""
import argparse
import csv
import hashlib
import json
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import tempfile


def sha256(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def tails(values):
    values = sorted(values)
    return tuple(values[(len(values) * p + 999) // 1000 - 1] for p in (500, 950, 990, 999)) + (values[-1],)


def read_samples(path, count):
    with path.open(newline="", encoding="utf-8") as source:
        rows = [{key: int(value) for key, value in row.items()} for row in csv.DictReader(source)]
    assert len(rows) == count, f"missing frames in {path}"
    assert all(row["frame"] == i for i, row in enumerate(rows)), f"frame index gap in {path}"
    return rows


def summarize(rows, report):
    values = [row["frame_us"] for row in rows]
    total = sum(values)
    assert abs(total / len(values) - report["frame_avg_us"]) < 0.000001, "inconsistent frame average"
    assert max(values) == report["frame_max_us"], "inconsistent largest interval"
    result = {"frames": len(rows), "seconds": total / 1_000_000,
              "vertices": sum(row["vertices"] for row in rows),
              "frame_us": tails(values), "draw_us": tails(row["draw_us"] for row in rows),
              "acquire_us": tails(row["acquire_us"] for row in rows),
              "submit_us": tails(row["submit_us"] for row in rows),
              "present_us": tails(row["present_us"] for row in rows),
              "over_4167": sum(v > 4167 for v in values),
              "over_8334": sum(v > 8334 for v in values),
              "over_16667": sum(v > 16667 for v in values),
              "unsubmitted": sum(row["submitted"] == 0 for row in rows),
              "display_error_abs_us": tails(abs(row["display_error_us"]) for row in rows),
              "display_catching_up": sum(row["flags"] & 1 != 0 for row in rows),
              "audio_underruns": report["audio_underruns"],
              "audio_clock_fallbacks": report["audio_clock_fallbacks"],
              "audio_sanity_failures": report["audio_sanity_failures"],
              "present_mode": report["present_mode"],
              "storage_growths": report["total_growth_events"]}
    # Divide the actual trace into elapsed-time quarters, not frame-count
    # quarters, so a growing hitch rate cannot be hidden in the whole-run p99.
    elapsed = 0
    windows = [[] for _ in range(4)]
    for row in rows:
        windows[min(3, elapsed * 4 // max(total, 1))].append(row)
        elapsed += row["frame_us"]
    result["quarters"] = []
    for window in windows:
        if not window:
            continue
        intervals = [row["frame_us"] for row in window]
        result["quarters"].append({"frames": len(window), "p999_us": tails(intervals)[3],
                                   "max_us": max(intervals), "over_8334": sum(v > 8334 for v in intervals),
                                   "display_error_p99_us": tails(abs(row["display_error_us"]) for row in window)[2]})
    return result


def run(binary, executable_hash, template_path, root, backend, run_index, args):
    template = json.loads(template_path.read_text(encoding="utf-8-sig"))
    name = template["name"]
    assert name and name.isascii() and all(c.isalnum() or c in "-_" for c in name), "invalid case name"
    location = root / name / f"{backend}-{run_index + 1}"
    location.mkdir(parents=True)
    data = location / "data"
    data.mkdir()
    source_data = (template_path.parent / template["data_dir"]).resolve(strict=True)
    config = source_data / "deadsync.ini"
    assert sha256(config).lower() == template["config_sha256"].lower(), "template config hash mismatch"
    shutil.copyfile(config, data / "deadsync.ini")
    template["simfile"] = str((template_path.parent / template["simfile"]).resolve(strict=True))
    template["data_dir"] = str(data)
    template["artifact_dir"] = str(location / "artifacts")
    if args.frames is not None:
        template["measured_frames"] = args.frames
    if args.warmup is not None:
        template["warmup_frames"] = args.warmup
    manifest = location / "case.json"
    manifest.write_text(json.dumps(template, indent=2), encoding="utf-8")
    env = os.environ.copy()
    env.pop("DEADSYNC_NATIVE_VULKAN_PREVIEW", None)
    env.pop("DEADSYNC_CASE_SCREENSHOT", None)  # Do not time screenshot readbacks.
    if backend == "native" and args.native_only_binary is None:
        env["DEADSYNC_NATIVE_VULKAN_PREVIEW"] = "1"
    log_path = location / "console.txt"
    print(f"{template['name']} {backend} run {run_index + 1}: {location}", flush=True)
    with log_path.open("w", encoding="utf-8") as log:
        completed = subprocess.run([str(binary), "--perf-case", str(manifest)], cwd=binary.parent,
                                   env=env, stdout=log, stderr=subprocess.STDOUT, timeout=args.timeout)
    console = log_path.read_text(encoding="utf-8", errors="replace")
    log_file = data / "deadsync.log"
    runtime_log = log_file.read_text(encoding="utf-8", errors="replace") if log_file.exists() else ""
    selected_native = "native-wsi context adapter=" in console or ("Vulkan WGPU-style native preview enabled" in runtime_log or "Vulkan (paced) native backend enabled" in runtime_log)
    assert selected_native == (backend == "native"), f"incorrect backend: {location}"
    assert "native-wsi validation:" not in console, f"Vulkan validation error: {location}"
    result_path = location / "artifacts" / "result.json"
    assert completed.returncode == 0 and result_path.is_file(), f"incomplete case: {location}"
    artifact = json.loads(result_path.read_text(encoding="utf-8"))
    report = artifact["pacing"]
    assert artifact["build"]["executable_sha256"] == executable_hash
    assert artifact["resolved"]["simfile_sha256"] == template["simfile_sha256"].lower()
    assert artifact["resolved"]["music_sha256"] == template["music_sha256"].lower()
    assert artifact["resolved"]["chart_hashes"] == [h.lower() for h in template["chart_hashes"]]
    count = template["measured_frames"]
    assert report["frames"] == count
    summary = summarize(read_samples(result_path.with_name("frames.csv"), count), report)
    print(json.dumps(summary), flush=True)
    (location / "summary.json").write_text(json.dumps(summary, indent=2), encoding="utf-8")
    return summary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, help="Preview-feature application executable beside its bundled assets")
    parser.add_argument("--native-only-binary", type=Path, help="Separate WGPU-free application (no preview environment variable)")
    parser.add_argument("cases", type=Path, nargs="+", help="Existing checked --perf-case templates")
    parser.add_argument("--runs", type=int, default=1)
    parser.add_argument("--frames", type=int, help="Optional explicit override of measured_frames")
    parser.add_argument("--warmup", type=int, help="Optional explicit override of warmup_frames")
    parser.add_argument("--backend", choices=("both", "wgpu", "native"), default="both")
    parser.add_argument("--timeout", type=int, default=450)
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    assert args.runs > 0
    binary = args.binary.resolve(strict=True)
    root = args.output.resolve() if args.output else Path(tempfile.mkdtemp(prefix="deadsync-vulkan-live-"))
    root.mkdir(parents=True, exist_ok=True)
    print(f"Live results: {root}", flush=True)
    native_binary = args.native_only_binary.resolve(strict=True) if args.native_only_binary else binary
    binaries = {"wgpu": binary, "native": native_binary}
    hashes = {backend: sha256(exe) for backend, exe in binaries.items()}
    for backend, digest in hashes.items():
        print(f"{backend} executable SHA-256: {digest}", flush=True)
    for case_index, case in enumerate(args.cases):
        data = {}
        for i in range(args.runs):
            order = ("wgpu", "native") if (case_index + i) % 2 == 0 else ("native", "wgpu")
            for backend in order:
                if args.backend not in ("both", backend):
                    continue
                data.setdefault(backend, []).append(run(binaries[backend], hashes[backend], case.resolve(strict=True), root, backend, i, args))
        print("| Backend | Frame p50 ms | p95 | p99 | p99.9 | Max | Draw p99 ms | >8.334 ms | >16.667 ms | Unsubmitted |")
        print("|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|")
        for backend, samples in data.items():
            metrics = [statistics.median(s["frame_us"][i] for s in samples) / 1000 for i in range(4)]
            metrics += [max(s["frame_us"][4] for s in samples) / 1000,
                        statistics.median(s["draw_us"][2] for s in samples) / 1000]
            counts = [sum(s[key] for s in samples) for key in ("over_8334", "over_16667", "unsubmitted")]
            print(f"| {backend} | " + " | ".join(f"{v:.3f}" for v in metrics) + " | "
                  + " | ".join(map(str, counts)) + " |", flush=True)


if __name__ == "__main__":
    main()
