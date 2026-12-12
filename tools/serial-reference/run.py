"""Isolated TeeJUSB comparison. No benchmark dependencies enter the game workspace."""
import argparse
import sys
from pathlib import Path
import shutil
import subprocess

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / "target/serial-reference" / sys.platform
BASE = "a4d401e422df025af1cc5d17119c220bf0fd56cb"
PROTOCOL = "crates/deadsync-input-fsr/src/teejusb/protocol.rs"


def previous(path):
    return subprocess.check_output(["git", "show", f"{BASE}:{path}"], cwd=ROOT)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--allocations", action="store_true")
    parser.add_argument("--pairs", type=int, default=24)
    args = parser.parse_args()
    OUT.mkdir(exist_ok=True, parents=True)
    (OUT / "Cargo.lock").write_bytes(previous("Cargo.lock"))
    (OUT / "before.rs").write_bytes(previous(PROTOCOL))
    shutil.copyfile(ROOT / PROTOCOL, OUT / "after.rs")
    for src in HERE.glob("*.rs"):
        shutil.copyfile(src, OUT / src.name)
    # The Windows byte-stream proxy requires a pair of synchronous pipe
    # handles. Keep this adapter out of the shipping serial API.
    serial = ROOT / "crates/deadlib-serial"
    for src in [serial / "Cargo.toml", *serial.glob("src/**/*.rs")]:
        dst = OUT / "native" / src.relative_to(serial)
        dst.parent.mkdir(exist_ok=True, parents=True)
        shutil.copyfile(src, dst)
    with (OUT / "native/src/windows.rs").open("a", encoding="utf-8") as f:
        f.write("\nimpl Port { pub fn from_pipe(h: OwnedHandle) -> Self { Self(h) } }\n")
    with (OUT / "native/src/windows/discovery.rs").open("a", encoding="utf-8") as f:
        f.write("\npub fn reset_classes() { CLASSES.with(|c| *c.borrow_mut() = None); }\n")
    with (OUT / "native/src/windows.rs").open("a", encoding="utf-8") as f:
        f.write("pub use discovery::reset_classes;\n")
    with (OUT / "native/src/lib.rs").open("a", encoding="utf-8") as f:
        f.write("\n#[cfg(windows)] pub use windows::reset_classes;\n")
    (OUT / "Cargo.toml").write_text("""
[workspace]
[package]
name = "serial-reference"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "serial-reference"
path = "main.rs"
[features]
allocations = []
[dependencies]
serialport = { version = "=4.10.1", default-features = false }
deadlib-serial = { path = "native" }
deadlib-serialize = { path = "../../../crates/deadlib-serialize" }
[profile.release]
opt-level = 3
lto = true
panic = "abort"
""", encoding="utf-8")
    cmd = ["cargo", "run", "--release", "--offline", "--manifest-path", str(OUT / "Cargo.toml")]
    if args.allocations:
        cmd.extend(["--features", "allocations"])
    subprocess.run(cmd + ["--", str(args.pairs)], cwd=ROOT, check=True)


if __name__ == "__main__":
    main()
