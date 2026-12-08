"""Compare fresh-process Vulkan initialization and adapter identity."""
import argparse
import os
from pathlib import Path
import re
import statistics
import subprocess
import tempfile


RESULT = re.compile(r"adapter-init init_us=(\d+) pixels=([0-9a-f]{16})")
NATIVE_ID = re.compile(r"native-wsi context adapter=.* vendor=0x([0-9a-f]+) device=0x([0-9a-f]+) pci=(\S+)")
REFERENCE_ID = re.compile(r"pacing adapter=AdapterInfo \{.*?vendor: (\d+), device: (\d+)")
REFERENCE_PCI = re.compile(r'device_pci_bus_id: "([^"]*)"')


def execute(binary, test, env, log):
    result = subprocess.run([str(binary), test, "--ignored", "--nocapture", "--test-threads=1"],
                            env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=120)
    output = result.stdout.decode("utf-8", errors="replace")
    log.write_text(output, encoding="utf-8")
    if result.returncode or "native-wsi validation:" in output:
        raise RuntimeError(f"Vulkan test failed: {log}")
    return output


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, help="Feature-enabled release facade test executable")
    parser.add_argument("--native-only-binary", type=Path, help="Separate WGPU-free candidate (no preview environment variable)")
    parser.add_argument("--previous", type=Path, help="Preserved native test executable before negotiation changes")
    parser.add_argument("--reference-probe", type=Path, help="Optional WGPU backend release unit test executable")
    parser.add_argument("--runs", type=int, default=5)
    args = parser.parse_args()
    assert args.runs > 0
    binary = args.binary.resolve(strict=True)
    root = Path(tempfile.mkdtemp(prefix="deadsync-vulkan-adapter-"))
    print(f"Logs: {root}", flush=True)
    env = os.environ.copy()
    env.pop("DEADSYNC_NATIVE_VULKAN_PREVIEW", None)
    env.pop("DEADLIB_WGPU_PACING_VISIBLE", None)
    env.pop("DEADLIB_WGPU_PACING_VIDEO", None)
    expected = None
    reference_pci = None
    if args.reference_probe:
        probe_env = {**env, "DEADLIB_WGPU_PACING_FRAMES": "128", "DEADLIB_WGPU_PACING_CLEAR_ONLY": "1"}
        output = execute(args.reference_probe.resolve(strict=True), "vulkan_presentation_reference", probe_env, root / "reference-adapter.txt")
        expected = tuple(map(int, REFERENCE_ID.search(output).groups()))
        reference_pci = REFERENCE_PCI.search(output).group(1)
        print(f"WGPU adapter PCI IDs: {expected[0]:04x}:{expected[1]:04x}, address {reference_pci or '?'}", flush=True)
    implementations = [("wgpu", binary, False)]
    if args.previous:
        implementations.append(("previous-native", args.previous.resolve(strict=True), True))
    implementations.append(("native", args.native_only_binary.resolve(strict=True) if args.native_only_binary else binary, True))
    samples = {name: [] for name, _, _ in implementations}
    digest = None
    actual = None
    native_pci = None
    # Prime driver shader caches once for each executable/backend. These
    # are fresh-process samples, not a forcibly cleared driver cache.
    for index in range(1 + args.runs):
        order = implementations if index % 2 else list(reversed(implementations))
        for name, exe, native in order:
            run_env = env.copy()
            if native and not (name == "native" and args.native_only_binary):
                run_env["DEADSYNC_NATIVE_VULKAN_PREVIEW"] = "1"
            output = execute(exe, "preview_adapter_initialization", run_env, root / f"{name}-{index}.txt")
            assert ("native-wsi context adapter=" in output) == native, "wrong backend"
            elapsed, pixels = RESULT.search(output).groups()
            if digest is None:
                digest = pixels
            assert pixels == digest, "first-frame pixels differ"
            if name == "native":
                vendor, device, pci = NATIVE_ID.search(output).groups()
                ids = (int(vendor, 16), int(device, 16))
                if actual is None:
                    actual = ids
                    native_pci = pci
                assert ids == actual, "native adapter changed between runs"
                assert pci == native_pci, "native PCI address changed between runs"
                if expected is not None:
                    assert actual == expected, "reference and native adapter PCI IDs differ"
                if reference_pci:
                    assert pci == reference_pci, "reference and native physical PCI addresses differ"
            if index:
                samples[name].append(int(elapsed))
            print(f"{name} {'prime' if not index else f'run {index}'}: {int(elapsed)/1000:.3f} ms", flush=True)
    print(f"First-frame digest {digest}; native PCI IDs {actual[0]:04x}:{actual[1]:04x}, address {native_pci}")
    print("| Backend | Median init ms | Min | Max |")
    print("|---|---:|---:|---:|")
    for name, values in samples.items():
        print(f"| {name} | {statistics.median(values)/1000:.3f} | {min(values)/1000:.3f} | {max(values)/1000:.3f} |")


if __name__ == "__main__":
    main()
