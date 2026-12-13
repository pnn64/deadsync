"""Build the two Windows Gaming Input implementations in an isolated workspace."""
import argparse
from pathlib import Path
import shutil
import subprocess

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / "target/wgi-check"
BASE = "fedda598233320248965bfdec31dd1982c833ccf"
BACKEND = "crates/deadlib-input-native/src/backend/wgi.rs"


def original(path):
    return subprocess.check_output(["git", "show", f"{BASE}:{path}"], cwd=ROOT).decode()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--allocations", action="store_true")
    parser.add_argument("--baseline", action="store_true")
    args = parser.parse_args()
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "Cargo.lock").write_text(original("Cargo.lock"))
    (OUT / "Cargo.toml").write_text("""
[workspace]
[package]
name = "wgi-reference"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "wgi-reference"
path = "main.rs"
[features]
allocations = []
[dependencies]
deadlib-input-native = { path = "../../crates/deadlib-input-native" }
deadlib-platform = { path = "../../crates/deadlib-platform" }
deadlib-log = { path = "../../crates/deadlib-log" }
windows = { version = "=0.101.0", features = ["Foundation_Collections","Gaming_Input","Win32_System_WinRT"] }
[profile.release]
opt-level = 3
lto = true
codegen-units = 1
panic = "abort"
""")
    for name in ("cycles.rs", "allocations.rs"):
        shutil.copyfile(HERE.parent / "serial-reference" / name, OUT / name)
    for name in ("main.rs", "fixture.rs"):
        shutil.copyfile(HERE / name, OUT / name)
    for side in ("old", "new"):
        old = side == "old" or args.baseline
        source = original(BACKEND) if old else (ROOT / BACKEND).read_text()
        if not old:
            shutil.copytree((ROOT / BACKEND).with_suffix(""), OUT / "wgi", dirs_exist_ok=True)
        setup = (HERE / ("before.rs" if old else "after.rs")).read_text()
        (OUT / f"{side}.rs").write_text(source + "\n" + setup + "\n" + (HERE / "probe.rs").read_text())
    cmd = ["cargo", "build", "--release", "--offline", "--target-dir", str(OUT / "target")]
    if args.allocations:
        cmd.extend(["--features", "allocations"])
    subprocess.run(cmd, check=True, cwd=OUT)


if __name__ == "__main__":
    main()
