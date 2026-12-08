"""Differential test and alternating release benchmark of the native main pass.

Pass prebuilt release test executables (cargo test --no-run) so no compilation
occurs during timing. No third-party Python dependencies.
"""
import argparse
import os
from pathlib import Path
import re
import statistics
import subprocess
import tempfile


CASES = ("Mailbox", "Mailbox + pressure", "Immediate", "FIFO")
PIXELS = re.compile(r"(?:scene|aft|video)-pixels (\d+) ([0-9a-f]{16})")
MODES = {
    "main": ("scene", 60, 128, {"DEADLIB_WGPU_PACING_MAIN_ONLY": "1"}),
    "aft": ("aft", 540, 132, {}),
    "video": ("video", 24, 132, {"DEADLIB_WGPU_PACING_VIDEO": "1"}),
}
PACING = re.compile(
    r"case vsync=(\w+) policy=(\w+) pressure=(\w+).*?"
    r"samples=(\d+).*?presented=(\d+) vertices=(\d+) pixels=([0-9a-f]{16})"
)
INTERVAL = re.compile(r"interval_ns p50=(\d+) p95=(\d+) p99=(\d+) max=(\d+)")


def run(binary, test, destination, settings):
    env = os.environ.copy()
    for key in (
        "DEADLIB_WGPU_PACING_CLEAR_ONLY",
        "DEADLIB_WGPU_PACING_MAIN_ONLY",
        "DEADLIB_WGPU_PACING_VIDEO",
        "DEADLIB_NATIVE_SCENE_CAPTURE_DIR",
        "DEADLIB_NATIVE_WSI_FORCE_FENCES",
        "DEADLIB_NATIVE_WSI_VALIDATION",
    ):
        env.pop(key, None)
    env.update({"DEADLIB_WGPU_PACING_VISIBLE": "1", **settings})
    with destination.open("w", encoding="utf-8") as output:
        result = subprocess.run(
            [str(binary), test, "--ignored", "--nocapture", "--test-threads=1"],
            env=env, stdout=output, stderr=subprocess.STDOUT,
        )
    contents = destination.read_text(encoding="utf-8", errors="replace")
    if result.returncode:
        raise RuntimeError(f"{test} failed; see {destination}\n{contents[-4000:]}")
    return contents


def compare_pixels(root, executables, mode):
    prefix, count, _, _ = MODES[mode]
    captures = {}
    for name, test in (
        ("wgpu", f"native_{prefix}_pixel_reference"),
        ("native", f"native_{prefix}_pixel_matrix"),
    ):
        directory = root / f"{name}-pixels"
        directory.mkdir()
        output = run(
            executables[name], test, root / f"{name}-matrix.txt",
            {"DEADLIB_NATIVE_SCENE_CAPTURE_DIR": str(directory)},
        )
        captures[name] = PIXELS.findall(output)
    assert len(captures["native"]) == len(captures["wgpu"]) == count
    assert [index for index, _ in captures["native"]] == [str(i) for i in range(count)]
    assert [index for index, _ in captures["wgpu"]] == [str(i) for i in range(count)]
    for (index, native_hash), (_, wgpu_hash) in zip(captures["native"], captures["wgpu"]):
        native = (root / "native-pixels" / f"{native_hash}.rgba").read_bytes()
        reference = (root / "wgpu-pixels" / f"{wgpu_hash}.rgba").read_bytes()
        assert len(native) == len(reference) == 96 * 96 * 4
        assert native == reference, f"pixel mismatch in case {index}: {native_hash} vs {wgpu_hash}"
    print(f"All {count} {mode} frames matched byte for byte.", flush=True)


def benchmark(root, executables, counts, mode):
    prefix, _, vertices_per_frame, settings = MODES[mode]
    timings = {"native": [], "wgpu": []}
    expected_hashes = {}
    for i, count in enumerate(counts):
        order = ("wgpu", "native") if i % 2 == 0 else ("native", "wgpu")
        for name in order:
            test = f"native_{prefix}_pacing" if name == "native" else "vulkan_presentation_reference"
            output = run(
                executables[name], test, root / f"{name}-run-{i + 1}.txt",
                {**settings, "DEADLIB_WGPU_PACING_FRAMES": str(count)},
            )
            cases = PACING.findall(output)
            assert len(cases) == 4
            for case, (vsync, policy, pressure, samples, presented, vertices, digest) in enumerate(cases):
                assert (vsync, policy, pressure) == (
                    ("false", "Mailbox", "false"), ("false", "Mailbox", "true"),
                    ("false", "Immediate", "false"), ("true", "Mailbox", "false"),
                )[case]
                assert int(samples) == int(presented) == count
                assert int(vertices) == count * vertices_per_frame
                # A streamed frame can have a different final video phase
                # depending on the requested sample count.
                key = (i, case) if mode == "video" else 0
                expected = expected_hashes.setdefault(key, digest)
                assert digest == expected, "pacing workload pixel mismatch"
            intervals = [tuple(map(int, m)) for m in INTERVAL.findall(output)]
            assert len(intervals) == 4
            timings[name].append(intervals)
            print(f"{name}: run {i + 1} complete ({count} frames per mode)", flush=True)
    print(f"All pacing runs matched pixel digest(s) {sorted(set(expected_hashes.values()))}; {sum(counts) * 4:,} sampled frames per backend.")
    print("| Mode | WGPU p50 | Native p50 | WGPU p95 | Native p95 | WGPU p99 | Native p99 | WGPU max | Native max |")
    print("|---|---:|---:|---:|---:|---:|---:|---:|---:|")
    for case, label in enumerate(CASES):
        values = []
        for metric in range(4):
            for name in ("wgpu", "native"):
                aggregate = max if metric == 3 else statistics.median
                values.append(aggregate(run[case][metric] for run in timings[name]) / 1_000_000)
        print(f"| {label} | " + " | ".join(f"{value:.3f}" for value in values) + " |")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("wgpu", type=Path, help="Release WGPU backend test executable")
    parser.add_argument("native", type=Path, help="Release native Vulkan backend test executable")
    parser.add_argument("--frames", nargs="+", type=int, default=[1024, 1024, 2048])
    parser.add_argument("--pixels-only", action="store_true")
    parser.add_argument("--mode", choices=MODES, default="main")
    args = parser.parse_args()
    assert all(count >= 100 for count in args.frames)
    root = Path(tempfile.mkdtemp(prefix="deadsync-wgpu-scene-"))
    print(f"Logs and captures: {root}", flush=True)
    executables = {"wgpu": args.wgpu.resolve(strict=True), "native": args.native.resolve(strict=True)}
    compare_pixels(root, executables, args.mode)
    if not args.pixels_only:
        benchmark(root, executables, args.frames, args.mode)


if __name__ == "__main__":
    main()
