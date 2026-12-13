"""Build the X11 idle comparison outside the workspace."""
import argparse
from pathlib import Path
import shutil
import subprocess

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / "target/idle-reference"
BASE = "4479064cbb15ca79d6aac4f30a9c115e06e622e3"
SOURCE = "crates/deadlib-platform/src/idle_inhibit/unix.rs"


def original(path):
    return subprocess.check_output(["git", "show", f"{BASE}:{path}"], cwd=ROOT)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", action="store_true")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--allocations", action="store_true")
    mode.add_argument("--system-allocations", action="store_true")
    args = parser.parse_args()
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "Cargo.lock").write_bytes(original("Cargo.lock"))
    (OUT / "old.rs").write_bytes(original(SOURCE))
    current = OUT / "old.rs" if args.baseline else ROOT / SOURCE
    shutil.copyfile(current, OUT / "native.rs")
    if not args.baseline:
        shutil.copytree(current.parent / "unix", OUT / "native", dirs_exist_ok=True)
    (OUT / "Cargo.toml").write_text("""
[workspace]
[package]
name = "idle-reference"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "idle-reference"
path = "main.rs"
[features]
allocations = []
heap = ["allocations"]
[dependencies]
deadlib-log = { path = "../../crates/deadlib-log" }
xcb = { version = "=1.7.1", features = ["dpms", "screensaver"] }
[profile.release]
opt-level = 3
lto = true
panic = "abort"
""")
    for name in ("cycles.rs", "allocations.rs"):
        shutil.copyfile(HERE.parent / "serial-reference" / name, OUT / name)
    shutil.copyfile(HERE / "main.rs", OUT / "main.rs")
    cmd = ["cargo", "build", "--release", "--offline", "--manifest-path", str(OUT / "Cargo.toml")]
    if args.system_allocations:
        shared = HERE.parent / "window-reference"
        shutil.copyfile(shared / "heap.rs", OUT / "heap.rs")
        obj = OUT / "heap.o"
        subprocess.run(["cc", "-O2", "-fPIC", "-c", shared / "heap.c", "-o", obj], check=True)
        cmd[1] = "rustc"
        cmd.extend(["--features", "heap", "--", "-C", f"link-arg={obj}"])
    elif args.allocations:
        cmd.extend(["--features", "allocations"])
    subprocess.run(cmd, check=True, cwd=ROOT)


if __name__ == "__main__":
    main()
