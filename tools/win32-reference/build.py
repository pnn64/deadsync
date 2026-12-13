"""Compare direct system imports with the last windows-sys build on Windows."""
import argparse
from pathlib import Path
import shutil
import subprocess
import tomllib

from abi import checks

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / "target/win32-check"
BASE = "80ea63181fc154f7c606a7eac41ac82d809e7645"
MODULES = {
    "win32": "deadlib-platform/src/win32.rs",
    "window": "deadlib-window/src/win32.rs",
    "input": "deadlib-input-native/src/backend/w32_raw_input/ffi.rs",
    "gdi": "deadlib-render-backend-software/src/surface/win32/ffi.rs",
    "serial": "deadsync-lights/src/litboard/win32.rs",
    "process": "deadsync-updater/src/cli/win32.rs",
}


def original(path):
    return subprocess.check_output(["git", "show", f"{BASE}:{path}"], cwd=ROOT).decode()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", action="store_true")
    parser.add_argument("--allocations", action="store_true")
    parser.add_argument("--target")
    args = parser.parse_args()
    OUT.mkdir(parents=True, exist_ok=True)
    features = set()
    for path in MODULES.values():
        manifest = original(f"crates/{path.split('/')[0]}/Cargo.toml")
        table = tomllib.loads(manifest)["target"]["cfg(windows)"]["dependencies"]
        features.update(table["windows-sys"]["features"])
    (OUT / "Cargo.toml").write_text(f"""
[workspace]
[package]
name = "win32-reference"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "win32-reference"
path = "main.rs"
[features]
allocations = []
[dependencies]
windows-sys = {{ version = "=0.101.0", features = {sorted(features)} }}
[profile.release]
opt-level = 3
lto = true
codegen-units = 1
panic = "abort"
""")
    for name in ("cycles.rs", "allocations.rs"):
        shutil.copyfile(HERE.parent / "serial-reference" / name, OUT / name)
    for name in ("main.rs", "probes.rs"):
        shutil.copyfile(HERE / name, OUT / name)
    if args.baseline:
        modules = "pub use old as new; mod abi {pub fn verify() {}}\n"
    else:
        modules = "extern crate self as deadlib_platform;\n"
        sources = {}
        for name, path in MODULES.items():
            source = (ROOT / "crates" / path).read_text(encoding="utf-8")
            # Include test-only SDK declarations in the comparison.
            sources[name] = source.replace("#[cfg(test)]", "")
            (OUT / f"{name}.rs").write_text(sources[name], encoding="utf-8")
            modules += f"mod {name};\n"
        modules += """mod new {
            use crate::{win32::*, window::*, input::*, gdi::BitBlt, gdi::SRCCOPY,
                serial::{GetCommState, DCB}, process::WaitForSingleObject};
            include!("probes.rs");
        }
"""
        (OUT / "abi.rs").write_text(checks(sources))
        modules += 'mod abi;\n'
    (OUT / "modules.rs").write_text(modules)
    cmd = ["cargo", "check" if args.target else "build", "--release", "--offline"]
    if args.target:
        cmd.extend(["--target", args.target])
    if args.allocations:
        cmd.extend(["--features", "allocations"])
    subprocess.run(cmd, check=True, cwd=OUT)


if __name__ == "__main__":
    main()
