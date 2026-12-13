"""Isolated Unix surface benchmark. The old dependencies never enter the workspace."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / "target/framebuffer-reference"
BASE = "819985e2d3afc0e112691c7ea7a51d61327812cd"
CRATE = "crates/deadlib-render-backend-software"


def original(path):
    return subprocess.check_output(["git", "show", f"{BASE}:{path}"], cwd=ROOT)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pairs", type=int, default=32)
    parser.add_argument("--baseline", action="store_true")
    parser.add_argument("--build-only", action="store_true")
    parser.add_argument("--allocations", action="store_true")
    parser.add_argument("--system-allocations", action="store_true")
    args = parser.parse_args()
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "Cargo.lock").write_bytes(original("Cargo.lock"))
    for name in ("mod.rs", "unix/mod.rs", "unix/x11.rs", "unix/wayland.rs"):
        dest = OUT / "old" / name
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(original(f"{CRATE}/src/surface/{name}"))
    current = ROOT / CRATE
    source = OUT / "old" if args.baseline else current / "src/surface"
    shutil.copytree(source, OUT / "src/surface", dirs_exist_ok=True)
    manifest = original(f"{CRATE}/Cargo.toml").decode()
    deps = manifest.split("[target.'cfg(all(unix, not(target_os = \"macos\")))'.dependencies]")[1].split("[target.")[0]
    (OUT / "Cargo.toml").write_text(f"""
[workspace]
[package]
name = "framebuffer-reference"
version = "0.0.0"
edition = "2024"
build = {str(not args.baseline).lower()}
[[bin]]
name = "framebuffer-reference"
path = "main.rs"
[features]
allocations = []
heap = ["allocations"]
[dependencies]
deadlib-window = {{ path = "../../crates/deadlib-window" }}
deadlib-log = {{ path = "../../crates/deadlib-log" }}
{deps}
[profile.release]
opt-level = 3
lto = true
panic = "abort"
""")
    if not args.baseline:
        shutil.copyfile(current / "build.rs", OUT / "build.rs")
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
    if not args.build_only:
        target = Path(os.environ.get("CARGO_TARGET_DIR", OUT / "target"))
        subprocess.run([target / "release/framebuffer-reference", str(args.pairs)], check=True, timeout=180)


if __name__ == "__main__":
    main()
