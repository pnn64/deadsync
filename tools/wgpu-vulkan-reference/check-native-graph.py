"""Verify the game graph and workspace lockfile no longer contain WGPU."""
import argparse
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parents[2]
FORBIDDEN = ("wgpu", "naga", "gpu-allocator", "shaderc", "pollster", "deadlib-render-backend-wgpu")


def permitted(name):
    return not any(name == prefix or name.startswith(prefix + "-") for prefix in FORBIDDEN)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("target", nargs="+", help="Rust target triples to verify")
    args = parser.parse_args()
    names = re.findall(r'^name = "([^"]+)"$', (ROOT / "Cargo.lock").read_text(), re.MULTILINE)
    assert all(map(permitted, names)), "removed dependency still in the game lockfile"
    assert not (ROOT / "crates/deadlib-render-backend-wgpu").exists()
    for target in args.target:
        result = subprocess.run([
            "cargo", "tree", "--locked", "-p", "deadsync", "--target", target,
            "-e", "normal,build", "--prefix", "none", "--format", "{p}",
        ], cwd=ROOT, check=True, text=True, stdout=subprocess.PIPE)
        packages = {match.group(0) for line in result.stdout.splitlines()
                    if (match := re.match(r"^\S+ v\S+", line))}
        assert all(permitted(package.split()[0]) for package in packages)
        print(f"{target}: {len(packages)} packages, no WGPU or runtime shader compilation")


if __name__ == "__main__":
    main()
