"""Compare the real DeadSync render facade, optionally using a WGPU-free candidate binary."""
import argparse
import os
from pathlib import Path
import re
import statistics
import subprocess
import tempfile

PIXELS = re.compile(r"app-pixels (\d+) ([0-9a-f]{16}) (\d+)x(\d+)")
CASES = re.compile(
    r"app-pacing case vsync=(\w+) policy=(\w+) pressure=(\w+) "
    r"samples=(\d+) presented=(\d+) vertices=(\d+) pixels=([0-9a-f]{16})"
)
INTERVALS = re.compile(r"interval_ns p50=(\d+) p95=(\d+) p99=(\d+) max=(\d+)")
LABELS = ["Mailbox", "Mailbox + pressure", "Immediate", "FIFO"]


def run(binary, native, test, log, settings, native_only=None):
    env = os.environ.copy()
    for key in ("DEADSYNC_NATIVE_VULKAN_PREVIEW", "DEADLIB_WGPU_PACING_VIDEO",
                "DEADLIB_NATIVE_SCENE_CAPTURE_DIR", "DEADLIB_WGPU_PACING_FRAMES"):
        env.pop(key, None)
    if native:
        if native_only is not None:
            binary = native_only
        else:
            env["DEADSYNC_NATIVE_VULKAN_PREVIEW"] = "1"
    env.update(settings)
    with log.open("w", encoding="utf-8") as output:
        result = subprocess.run(
            [str(binary), test, "--ignored", "--nocapture", "--test-threads=1"],
            env=env, stdout=output, stderr=subprocess.STDOUT,
        )
    contents = log.read_text(encoding="utf-8", errors="replace")
    if result.returncode or "native-wsi validation:" in contents:
        raise RuntimeError(f"{test} failed; see {log}\n{contents[-4000:]}")
    assert ("native-wsi context adapter=" in contents) == native, "wrong backend selected"
    return contents


def compare_pixels(binary, root, native_only=None):
    captures = {}
    for name in ("wgpu", "native"):
        directory = root / f"{name}-pixels"
        directory.mkdir()
        output = run(binary, name == "native", "preview_application_pixels",
                     root / f"{name}-pixels.txt",
                     {"DEADLIB_NATIVE_SCENE_CAPTURE_DIR": str(directory)}, native_only)
        captures[name] = PIXELS.findall(output)
    assert len(captures["wgpu"]) == len(captures["native"]) == 627
    for index, (reference, native) in enumerate(zip(captures["wgpu"], captures["native"])):
        assert reference[0] == native[0] == str(index)
        assert reference[2:] == native[2:], f"extent mismatch in {index}"
        a = (root / "wgpu-pixels" / f"{index:04}.rgba").read_bytes()
        b = (root / "native-pixels" / f"{index:04}.rgba").read_bytes()
        assert len(a) == len(b) == int(reference[2]) * int(reference[3]) * 4
        assert a == b, f"application pixel mismatch {index}: {reference[1]} != {native[1]}"
    print("627 application-facade captures matched byte for byte.", flush=True)


def benchmark(binary, root, counts, video, native_only=None):
    workload = "video" if video else "aft"
    results = {"wgpu": [], "native": []}
    digests = {}
    for run_index, count in enumerate(counts):
        settings = {"DEADLIB_WGPU_PACING_FRAMES": str(count)}
        if video:
            settings["DEADLIB_WGPU_PACING_VIDEO"] = "1"
        order = ("wgpu", "native") if run_index % 2 == 0 else ("native", "wgpu")
        for name in order:
            output = run(binary, name == "native", "preview_application_pacing",
                         root / f"{workload}-{name}-{run_index+1}.txt", settings, native_only)
            cases = CASES.findall(output)
            assert len(cases) == 4
            for index, (vsync, policy, pressure, samples, presented, verts, digest) in enumerate(cases):
                assert (vsync, policy, pressure) == (
                    ("false","Mailbox","false"), ("false","Mailbox","true"),
                    ("false","Immediate","false"), ("true","Mailbox","false"),
                )[index]
                assert int(samples) == int(presented) == count
                assert int(verts) == count * 132
                key = (run_index, index) if video else 0
                assert digests.setdefault(key, digest) == digest
            intervals = [tuple(map(int, case)) for case in INTERVALS.findall(output)]
            assert len(intervals) == 4
            results[name].append(intervals)
            print(f"{workload} {name}: run {run_index+1}, {count} frames/mode", flush=True)
    print(f"{workload}: {sum(counts)*4:,} samples/backend; digest(s) {sorted(set(digests.values()))}")
    print("| Mode | WGPU p50 | Native p50 | WGPU p95 | Native p95 | WGPU p99 | Native p99 | WGPU max | Native max |")
    print("|---|---:|---:|---:|---:|---:|---:|---:|---:|")
    for case, label in enumerate(LABELS):
        values = []
        for metric in range(4):
            for name in ("wgpu", "native"):
                aggregate = max if metric == 3 else statistics.median
                values.append(aggregate(run[case][metric] for run in results[name])/1_000_000)
        print(f"| {label} | " + " | ".join(f"{value:.3f}" for value in values) + " |")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--native-only-binary", type=Path, help="Separate WGPU-free test binary (no preview environment variable)")
    parser.add_argument("--frames", nargs="+", type=int, default=[1024,1024,2048])
    parser.add_argument("--pixels-only", action="store_true")
    args = parser.parse_args()
    assert all(count>=100 for count in args.frames)
    binary = args.binary.resolve(strict=True)
    native_only = args.native_only_binary.resolve(strict=True) if args.native_only_binary else None
    root = Path(tempfile.mkdtemp(prefix="deadsync-vulkan-app-"))
    print(f"Logs and captures: {root}", flush=True)
    compare_pixels(binary, root, native_only)
    if not args.pixels_only:
        benchmark(binary, root, args.frames, False, native_only)
        benchmark(binary, root, args.frames, True, native_only)


if __name__ == "__main__":
    main()
