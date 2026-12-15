"""Build the paired window and software surface probes against the last C implementation."""
from pathlib import Path
import argparse
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[2]
BASE = "e326e1e13bab57408202b46b53b5f3d7ceab5af1"
OUT = ROOT / "target/unix-reference"


def original(path, dest):
    dest.parent.mkdir(parents=True, exist_ok=True)
    dest.write_bytes(subprocess.check_output(["git", "show", f"{BASE}:{path}"], cwd=ROOT))


def build(kind, mode):
    window = kind == "window"
    dest = OUT / kind
    dest.mkdir(parents=True, exist_ok=True)
    probe = ROOT / "tools" / (kind + "-reference")
    shutil.copyfile(probe / "main.rs", dest / "main.rs")
    for name in ("cycles.rs", "allocations.rs"):
        shutil.copyfile(ROOT / "tools/serial-reference" / name, dest / name)
    root = (ROOT / "crates").as_posix()
    if window:
        old = dest / "original"
        prefix = "crates/deadlib-window/"
        files = subprocess.check_output(["git", "ls-tree", "-r", "--name-only", BASE, prefix], cwd=ROOT)
        for file in files.decode().splitlines():
            original(file, old / file[len(prefix):])
        manifest = old / "Cargo.toml"
        manifest.write_text(manifest.read_text().replace('name = "deadlib-window"', 'name = "original"')
                            .replace('path = "../', f'path = "{root}/'))
        cycles = dest / "cycles.rs"
        cycles.write_text(cycles.read_text().replace("struct Cycles", "pub struct Cycles")
                          .replace("fn new()", "pub fn new()").replace("fn read(", "pub fn read("))
        # The two window crates define distinct handle traits.
        main = dest / "main.rs"
        main.write_text(main.read_text().replace("use original::raw_window_handle",
                        "use native::raw_window_handle::{HasDisplayHandle as _, HasWindowHandle as _};\n    use original::raw_window_handle"))
        deps = f'original = {{ path = "original" }}\nnative = {{ package = "deadlib-window", path = "{root}/deadlib-window" }}'
    else:
        prefix = "crates/deadlib-render-backend-software"
        original(prefix + "/build.rs", dest / "build.rs")
        shutil.copyfile(ROOT / "build_support/appkit.rs", OUT / "appkit.rs")
        script = dest / "build.rs"
        script.write_text(script.read_text().replace("../../build_support/appkit.rs", "../appkit.rs")
                          .replace("src/surface/unix/", "old/unix/"))
        for file in ("mod.rs", "unix/mod.rs", "unix/x11.rs", "unix/wayland.rs",
                     "unix/storage.c", "unix/x11.c", "unix/wayland.c"):
            original(prefix + "/src/surface/" + file, dest / "old" / file)
        shutil.copytree(ROOT / prefix / "src/surface", dest / "src/surface", dirs_exist_ok=True)
        deps = f'deadlib-window = {{ path = "{root}/deadlib-window" }}\ndeadlib-log = {{ path = "{root}/deadlib-log" }}'
    (dest / "Cargo.toml").write_text(f"""
[workspace]
[package]
name = "{kind}-reference"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "{kind}-reference"
path = "main.rs"
[features]
baseline = []
allocations = []
heap = ["allocations"]
[dependencies]
{deps}
[profile.release]
opt-level = 3
lto = true
panic = "abort"
""")
    cmd = ["cargo", "rustc", "--release", "--offline", "--target-dir", str(OUT / "target")]
    if mode == "heap":
        shared = ROOT / "tools/window-reference"
        shutil.copyfile(shared / "heap.rs", dest / "heap.rs")
        obj = dest / "heap.o"
        subprocess.run(["cc", "-O2", "-fPIC", "-c", shared / "heap.c", "-o", obj], check=True)
        cmd.extend(["--features", "heap", "--", "-C", f"link-arg={obj}"])
    elif mode == "allocations":
        cmd.extend(["--features", "allocations"])
    subprocess.run(cmd, check=True, cwd=dest)
    shutil.copyfile(OUT / "target/release" / (kind + "-reference"), OUT / (kind + "-" + mode))
    (OUT / (kind + "-" + mode)).chmod(0o755)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kind", choices=("window", "framebuffer"))
    parser.add_argument("mode", choices=("cycles", "allocations", "heap"))
    args = parser.parse_args()
    build(args.kind, args.mode)
