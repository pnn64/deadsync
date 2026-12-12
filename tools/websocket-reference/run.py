"""Run a paired WebSocket comparison outside the game workspace."""
import argparse
from pathlib import Path
import shutil
import subprocess
import sys

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / "target/websocket-reference" / sys.platform
BASE = "9b0680a7aa4b80ad56e948285b4fe059987ca583"


def original(path):
    return subprocess.check_output(["git", "show", f"{BASE}:{path}"], cwd=ROOT)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target")
    parser.add_argument("--pairs", type=int, default=32)
    parser.add_argument("--allocations", action="store_true")
    parser.add_argument("--baseline", action="store_true")
    args = parser.parse_args()
    OUT.mkdir(exist_ok=True, parents=True)
    (OUT / "Cargo.lock").write_bytes(original("Cargo.lock"))
    for name in ("cycles.rs", "allocations.rs"):
        shutil.copyfile(HERE.parent / "serial-reference" / name, OUT / name)
    shutil.copyfile(HERE / "main.rs", OUT / "main.rs")
    previous = original("crates/deadsync-online/Cargo.toml").decode().splitlines()
    dependency = next(line for line in previous if line.startswith("tungstenite ="))
    (OUT / "Cargo.toml").write_text("""
[workspace]
[package]
name = "websocket-reference"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "websocket-reference"
path = "main.rs"
[features]
allocations = []
baseline = []
[dependencies]
""" + dependency + """
deadlib-websocket = { path = "../../../crates/deadlib-websocket" }
[profile.release]
opt-level = 3
lto = true
panic = "abort"
""", encoding="utf-8")
    win7 = args.target and "-win7-" in args.target
    cmd = ["cargo", "+nightly", "run", "-Zbuild-std=std,panic_abort"] if win7 else ["cargo", "run"]
    cmd.extend(["--release", "--offline", "--manifest-path", str(OUT / "Cargo.toml")])
    if args.target:
        cmd.extend(["--target", args.target])
    if args.allocations:
        cmd.extend(["--features", "allocations"])
    if args.baseline:
        cmd.extend(["--features", "baseline"])
    subprocess.run(cmd + ["--", str(args.pairs)], cwd=ROOT, check=True)


if __name__ == "__main__":
    main()
