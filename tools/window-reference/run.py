"""Window benchmarks in an isolated Cargo workspace with the original backend."""
import argparse
from pathlib import Path
import os
import shutil
import subprocess

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / "target/window-reference"
BASE = "2e097e8fc7070c59d1855502bb1d5bc8ccce5c45"


def original(path):
    return subprocess.check_output(["git", "show", f"{BASE}:{path}"], cwd=ROOT).decode()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pairs", type=int, default=32)
    parser.add_argument("--allocations", action="store_true")
    parser.add_argument("--system-allocations", action="store_true", help="Linux glibc only")
    parser.add_argument("--baseline", action="store_true")
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--dispatch", action="store_true")
    parser.add_argument("--scancodes", action="store_true")
    args = parser.parse_args()
    if args.dispatch and (args.allocations or args.system_allocations):
        parser.error("--dispatch measures cycles and needs a timing build")
    old = OUT / "original"
    old.mkdir(parents=True, exist_ok=True)
    (OUT / "Cargo.lock").write_text(original("Cargo.lock"))
    src = "crates/deadlib-window/"
    for path in subprocess.check_output(["git", "ls-tree", "-r", "--name-only", BASE, src+"src"], cwd=ROOT).decode().splitlines():
        p = old / path[len(src):]
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(original(path))
    manifest = original(src+"Cargo.toml").replace('name = "deadlib-window"', 'name = "original"')
    (old / "Cargo.toml").write_text(manifest.replace('path = "../', 'path = "' + (ROOT / "crates").as_posix() + '/'))
    dep = '' if args.baseline else f'native = {{ package = "deadlib-window", path = "{(ROOT/src).as_posix()}" }}'
    (OUT / "Cargo.toml").write_text("""
[workspace]
[package]
name = "window-reference"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "window-reference"
path = "main.rs"
[features]
allocations = []
heap = [\"allocations\"]
baseline = []
[dependencies]
original = { path = "original" }
""" + dep + """
[profile.release]
opt-level = 3
lto = true
panic = "abort"
""")
    for name in ("cycles.rs", "allocations.rs"):
        shutil.copyfile(HERE.parent / "serial-reference" / name, OUT / name)
    # Share the same per-thread hardware counter with the event pump.
    cycles = OUT / "cycles.rs"
    cycles.write_text(cycles.read_text().replace("struct Cycles", "pub struct Cycles")
                      .replace("fn new()", "pub fn new()").replace("fn read(", "pub fn read("))
    shutil.copyfile(HERE / "main.rs", OUT / "main.rs")
    cmd = ["cargo", "build", "--release", "--offline", "--manifest-path", str(OUT / "Cargo.toml")]
    if args.scancodes:
        cmd[1] = "test"
        subprocess.run(cmd + ["-p", "original", "native_scancodes_match_winit_for_every_u16_code"], check=True, cwd=ROOT)
        return
    if args.system_allocations:
        shutil.copyfile(HERE / "heap.rs", OUT / "heap.rs")
        obj = OUT / "heap.o"
        subprocess.run(["cc", "-std=gnu11", "-O2", "-fPIC", "-c", HERE / "heap.c", "-o", obj], check=True)
        cmd[1] = "rustc"
        cmd.extend(["--features", "heap"])
    elif args.allocations:
        cmd.extend(["--features", "allocations"])
    if args.baseline:
        cmd.extend(["--features", "baseline"])
    if args.system_allocations:
        cmd.extend(["--", "-C", f"link-arg={obj}"])
    subprocess.run(cmd, check=True, cwd=ROOT)
    target = Path(os.environ.get("CARGO_TARGET_DIR", OUT / "target"))
    exe = (target / "release/window-reference").resolve()
    if args.check:
        def check(side):
            output = subprocess.check_output([exe, str(args.pairs), side], timeout=30, text=True)
            print(output, end="")
            # The old adapter wrapped the native error in a second tuple.
            return output.replace("NotSupportedError(NotSupportedError)", "NotSupportedError")
        if check("old") != check("new"):
            raise SystemExit("window output differs from reference")
    else:
        mode = "dispatch" if args.dispatch else "bench"
        subprocess.run([exe, str(args.pairs), mode], check=True, timeout=120)


if __name__ == "__main__":
    main()
