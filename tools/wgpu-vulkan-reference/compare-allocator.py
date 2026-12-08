"""Compare real asset loading, replacement and disposal in the Vulkan facade."""
import argparse
import os
from pathlib import Path
import re
import statistics
import subprocess
import tempfile

RESULT = re.compile(
    r"asset-pressure assets=(\d+) replacements=(\d+) create_us=(\d+) "
    r"load_us=(\d+) replace_us=(\d+) dispose_us=(\d+) pixels=([0-9a-f]{16})"
)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, help="Feature-enabled release facade test executable")
    parser.add_argument("--dedicated", type=Path, help="Optional preserved pre-pooling executable")
    parser.add_argument("--runs", type=int, default=3)
    args = parser.parse_args()
    assert args.runs > 0
    binary = args.binary.resolve(strict=True)
    implementations = [("wgpu", binary, False)]
    if args.dedicated:
        implementations.append(("dedicated", args.dedicated.resolve(strict=True), True))
    implementations.append(("pooled", binary, True))
    root = Path(tempfile.mkdtemp(prefix="deadsync-vulkan-alloc-"))
    print(f"Logs: {root}", flush=True)
    samples = {name: [] for name, _, _ in implementations}
    expected = None
    for run in range(args.runs):
        for name, exe, native in implementations:
            env = os.environ.copy()
            env.pop("DEADSYNC_NATIVE_VULKAN_PREVIEW", None)
            if native:
                env["DEADSYNC_NATIVE_VULKAN_PREVIEW"] = "1"
            result = subprocess.run(
                [str(exe), "preview_asset_pressure", "--ignored", "--nocapture", "--test-threads=1"],
                env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            )
            log = result.stdout.decode("utf-8", errors="replace")
            path = root / f"{name}-{run+1}.txt"
            path.write_text(log, encoding="utf-8")
            assert result.returncode == 0, path
            assert ("native-wsi context adapter=" in log) == native, "wrong backend selected"
            count, replacements, *values, digest = RESULT.search(log).groups()
            assert int(count) == 1600 and int(replacements) == 1024
            if expected is None:
                expected = digest
            assert expected == digest, "asset pressure pixel mismatch"
            samples[name].append([int(value) for value in values])
            print(f"{name} run {run+1}: {values} µs", flush=True)
    print(f"Identical capture digest: {expected}")
    print("| Backend | Create ms | Load + draw + idle ms | Replace ms | Dispose ms |")
    print("|---|---:|---:|---:|---:|")
    for name, values in samples.items():
        print(f"| {name} | " + " | ".join(f"{statistics.median(v[i] for v in values)/1000:.3f}" for i in range(4)) + " |")


if __name__ == "__main__":
    main()
