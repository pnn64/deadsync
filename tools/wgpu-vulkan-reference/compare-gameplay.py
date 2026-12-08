"""Compare the actual gameplay-composition fixture through the two Vulkan backends."""
import argparse
import os
from pathlib import Path
import re
import statistics
import subprocess
import tempfile


CAPTURES = ("single-p1", "single-p2", "reverse-p1", "versus", "scripted-versus")
RESULT = re.compile(r"gameplay-pacing samples=(\d+) vertices=(\d+) pixels=([0-9a-f]{16})")
INTERVAL = re.compile(
    r"gameplay-pacing interval_ns p50=(\d+) p95=(\d+) p99=(\d+) "
    r"p999=(\d+) max=(\d+) over_4ms=(\d+) over_8ms=(\d+)"
)


def run(binary, root, native, name, count, vsync):
    directory = root / name
    directory.mkdir()
    log = root / f"{name}.txt"
    env = os.environ.copy()
    for key in ("DEADSYNC_NATIVE_VULKAN_PREVIEW", "DEADSYNC_NATIVE_GAMEPLAY_VSYNC",
                "DEADSYNC_NATIVE_GAMEPLAY_PACING_FRAMES", "DEADSYNC_NATIVE_GAMEPLAY_CAPTURE_DIR"):
        env.pop(key, None)
    if native:
        env["DEADSYNC_NATIVE_VULKAN_PREVIEW"] = "1"
    if vsync:
        env["DEADSYNC_NATIVE_GAMEPLAY_VSYNC"] = "1"
    env["DEADSYNC_NATIVE_GAMEPLAY_PACING_FRAMES"] = str(count)
    env["DEADSYNC_NATIVE_GAMEPLAY_CAPTURE_DIR"] = str(directory)
    with log.open("w", encoding="utf-8") as output:
        result = subprocess.run(
            [str(binary), "native_gameplay_composition_captures", "--ignored", "--nocapture", "--test-threads=1"],
            env=env, stdout=output, stderr=subprocess.STDOUT,
        )
    contents = log.read_text(encoding="utf-8", errors="replace")
    if result.returncode or "native-wsi validation:" in contents:
        raise RuntimeError(f"Gameplay test failed: {log}")
    assert ("native-wsi context adapter=" in contents) == native, "wrong backend selected"
    captures = {name: (directory / f"{name}.rgba").read_bytes()
                for name in CAPTURES + (("gameplay-pacing",) if count else ())}
    assert all(len(pixels) == 640 * 480 * 4 for pixels in captures.values()), "capture extent changed"
    if count:
        frames, vertices, digest = RESULT.search(contents).groups()
        assert int(frames) == count and int(vertices) > 0
        metrics = tuple(map(int, INTERVAL.search(contents).groups()))
        print(f"{name}: {frames} frames, {vertices} vertices, {digest}, interval ns {metrics}", flush=True)
        return captures, (vertices, digest), metrics
    print(f"{name}: five gameplay captures", flush=True)
    return captures, None, None


def compare(a, b):
    assert a.keys() == b.keys()
    for key in a:
        assert a[key] == b[key], f"gameplay pixel mismatch: {key}"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, help="Feature-enabled release shell test executable")
    parser.add_argument("--frames", type=int, default=16384)
    parser.add_argument("--runs", type=int, default=1)
    parser.add_argument("--modes", nargs="+", choices=("mailbox", "fifo"), default=["mailbox", "fifo"])
    args = parser.parse_args()
    assert args.frames >= 0 and args.runs > 0
    binary = args.binary.resolve(strict=True)
    root = Path(tempfile.mkdtemp(prefix="deadsync-vulkan-gameplay-"))
    print(f"Logs and captures: {root}", flush=True)
    a, _, _ = run(binary, root, False, "wgpu-pixels", 0, False)
    b, _, _ = run(binary, root, True, "native-pixels", 0, False)
    compare(a, b)
    print("Five gameplay captures matched byte for byte.", flush=True)
    if not args.frames:
        return
    for mode in args.modes:
        data = {"wgpu": [], "native": []}
        for i in range(args.runs):
            order = ("wgpu", "native") if i % 2 == 0 else ("native", "wgpu")
            pair = {}
            for backend in order:
                captures, identity, metrics = run(binary, root, backend == "native",
                                                   f"{mode}-{backend}-{i+1}", args.frames, mode == "fifo")
                pair[backend] = (captures, identity)
                data[backend].append(metrics)
            compare(pair["wgpu"][0], pair["native"][0])
            assert pair["wgpu"][1] == pair["native"][1], "different gameplay workload"
        print(f"{mode}: {args.runs * args.frames:,} samples/backend, six matching captures per run.")
        print("| Backend | p50 ms | p95 ms | p99 ms | p99.9 ms | max ms | >4.167 ms | >8.334 ms |")
        print("|---|---:|---:|---:|---:|---:|---:|---:|")
        for backend, samples in data.items():
            percentiles = [statistics.median(row[i] for row in samples) / 1_000_000 for i in range(4)]
            maximum = max(row[4] for row in samples) / 1_000_000
            misses = [sum(row[i] for row in samples) for i in (5, 6)]
            print(f"| {backend} | " + " | ".join(f"{v:.3f}" for v in (*percentiles, maximum))
                  + " | " + " | ".join(map(str, misses)) + " |")


if __name__ == "__main__":
    main()
