"""Differential and paired performance tests for the thread RNG and pack shuffles."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / "target/random-reference" / sys.platform
SRC = "crates/deadlib-random/src"
BASE = "22cf4e57ec41ec7e7c4c05f5df8a579d00a00a5d"


def original(path):
    return subprocess.check_output(["git", "show", f"{BASE}:{path}"], cwd=ROOT).decode()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pairs", type=int, default=32)
    parser.add_argument("--allocations", action="store_true")
    parser.add_argument("--baseline", action="store_true")
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--target")
    parser.add_argument("--sse2", action="store_true", help="compare x86 fallback paths")
    args = parser.parse_args()
    OUT.mkdir(exist_ok=True, parents=True)
    (OUT / "Cargo.lock").write_text(original("Cargo.lock"))
    for name in ("cycles.rs", "allocations.rs"):
        shutil.copyfile(HERE.parent / "serial-reference" / name, OUT / name)
    if args.allocations:
        with (OUT / "allocations.rs").open("a") as helper:
            helper.write((HERE / "first.rs").read_text())
    shutil.copyfile(HERE / "main.rs", OUT / "main.rs")
    if not args.baseline:
        shutil.copytree(ROOT / SRC, OUT / "native", dirs_exist_ok=True)
        with (OUT / "native/lib.rs").open("a") as lib:
            lib.write((HERE / "check.rs").read_text())
    (OUT / "Cargo.toml").write_text("""
[workspace]
[package]
name = "random-reference"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "random-reference"
path = "main.rs"
[features]
allocations = []
baseline = []
[dependencies]
rand = "=0.10.5"
[profile.release]
opt-level = 3
lto = true
panic = "abort"
""")
    cmd = ["cargo", "run", "--bin", "random-reference", "--release", "--offline", "--manifest-path", str(OUT / "Cargo.toml")]
    if args.sse2:
        os.environ["CARGO_ENCODED_RUSTFLAGS"] = '--cfg\x1fchacha20_backend="sse2"'
        if not args.baseline:
            module = OUT / "native/chacha.rs"
            detect = 'std::is_x86_feature_detected!("avx2")'
            assert detect in module.read_text()
            module.write_text(module.read_text().replace(detect, "false"))
    if args.target:
        cmd.extend(["--target", args.target])
        if "win7" in args.target:
            cmd.insert(1, "+nightly")
            cmd.append("-Zbuild-std=std,panic_abort")
    if args.allocations:
        cmd.extend(["--features", "allocations"])
    if args.baseline:
        cmd.extend(["--features", "baseline"])
    subprocess.run(cmd + ["--", str(args.pairs), "check" if args.check else "measure"],
                   cwd=ROOT, check=True)


if __name__ == "__main__":
    main()
