"""Compile both handle implementations for the same live Window, outside the workspace."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / "target" / ("handle-reference-" + os.name)
BASE = "2a4a118644652c103f3e1c481e9ecd53d4fd0875"
WINDOW = "crates/deadlib-window"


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
    shutil.copytree(ROOT / WINDOW / "src", OUT / "src", dirs_exist_ok=True)
    shutil.copyfile(ROOT / WINDOW / "build.rs", OUT / "build.rs")
    # Use the pinned manifest for the reference dependency. Add its trait
    # implementations inside each private backend so they see the same owner.
    for backend in ("win32", "desktop"):
        path = f"src/backend/{backend}/window.rs"
        old = original(f"{WINDOW}/{path}").decode().split("impl HasWindowHandle for Window {")[1]
        old = "impl HasWindowHandle for Window {" + old.split("fn client_size(")[0]
        old = old.replace("use raw_window_handle::*;", "")
        imports = ("use super::{GetModuleHandleW, NonZeroIsize, ptr};" if backend == "win32" else
                   """use super::address;
                   #[cfg(target_os = "macos")] use super::main_thread;
                   #[cfg(not(target_os = "macos"))] use super::WAYLAND;""")
        with (OUT / path).open("a") as source:
            source.write("\nmod reference { use super::Window; use ::raw_window_handle::*;\n")
            source.write(imports + "\n" + old + "\n}\n")
    manifest = original(f"{WINDOW}/Cargo.toml").decode().replace('path = "../', 'path = "../../crates/')
    (OUT / "Cargo.toml").write_text(manifest + """
[workspace]
[[bin]]
name = "handle-reference"
path = "main.rs"
[features]
allocations = []
heap = ["allocations"]
[profile.release]
opt-level = 3
lto = true
panic = "abort"
""")
    for name in ("cycles.rs", "allocations.rs"):
        shutil.copyfile(HERE.parent / "serial-reference" / name, OUT / name)
    shutil.copyfile(HERE / "parity.rs", OUT / "parity.rs")
    main_rs = (HERE / "main.rs").read_text()
    if args.baseline:
        main_rs = main_rs.replace("raw_window_handle as native, ", "")
        main_rs = main_rs.replace("use raw_window_handle as old;", "use raw_window_handle as old;\nuse raw_window_handle as native;")
    (OUT / "main.rs").write_text(main_rs)
    cmd = ["cargo", "build", "--release", "--offline", "--manifest-path", str(OUT / "Cargo.toml")]
    if args.system_allocations:
        shared = HERE.parent / "window-reference"
        shutil.copyfile(shared / "heap.rs", OUT / "heap.rs")
        obj = OUT / "heap.o"
        subprocess.run(["cc", "-O2", "-fPIC", "-c", shared / "heap.c", "-o", obj], check=True)
        cmd[1] = "rustc"
        cmd.extend(["--features", "heap", "--bin", "handle-reference", "--", "-C", f"link-arg={obj}"])
    elif args.allocations:
        cmd.extend(["--features", "allocations"])
    subprocess.run(cmd, check=True, cwd=ROOT)


if __name__ == "__main__":
    main()
