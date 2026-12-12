"""Paired HID discovery and report benchmarks against the last pre-refactor tree."""
import argparse
import os
import shlex
from pathlib import Path
import shutil
import subprocess
import sys

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / "target/hid-reference" / sys.platform
BASE = "c137715b91061edd69df8b5be17e1af6b4f370d8"
HID = "crates/deadlib-hid"


def original(path):
    return subprocess.check_output(["git", "show", f"{BASE}:{path}"], cwd=ROOT).decode()


def prepare(name, old):
    dest = OUT / name
    paths = (subprocess.check_output(["git", "ls-tree", "-r", "--name-only", BASE, HID + "/src"],
                                     cwd=ROOT).decode().splitlines() if old else
             [p.relative_to(ROOT).as_posix() for p in (ROOT / HID / "src").rglob("*.rs")])
    for path in [*paths, HID + "/Cargo.toml"]:
        content = original(path) if old else (ROOT / path).read_text(encoding="utf-8")
        if path.endswith("Cargo.toml"):
            content = content.replace('name = "deadlib-hid"', f'name = "{name}"')
        if path.endswith("windows/device.rs"):
            content = content.replace("fn copy_input_report(", "pub fn copy_input_report(")
            content = content.replace("struct ReportIo {", "pub struct ReportIo {")
            for fn in ["new(size:", "fill(&mut"]:
                content = content.replace("fn " + fn, "pub fn " + fn)
            content += "\nimpl ReportIo { pub fn bytes(&self) -> &[u8] { &self.buffer } }\n"
        if path.endswith("windows/mod.rs"):
            content += "\npub use device::{ReportIo, copy_input_report};\n"
        if path.endswith("src/lib.rs"):
            content += "\n#[cfg(windows)] pub use windows::{ReportIo, copy_input_report};\n"
        out = dest / Path(path).relative_to(HID)
        out.parent.mkdir(exist_ok=True, parents=True)
        out.write_text(content, encoding="utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fixture", action="store_true", help="run under umockdev on Linux x86_64")
    parser.add_argument("--target")
    parser.add_argument("--pairs", type=int, default=32)
    parser.add_argument("--allocations", action="store_true")
    parser.add_argument("--baseline", action="store_true")
    args = parser.parse_args()
    prepare("before", True)
    prepare("after", args.baseline)
    (OUT / "Cargo.lock").write_text(original("Cargo.lock"), encoding="utf-8")
    for path in ["cycles.rs", "allocations.rs"]:
        shutil.copyfile(HERE.parent / "serial-reference" / path, OUT / path)
    shutil.copyfile(HERE / "main.rs", OUT / "main.rs")
    (OUT / "build.rs").write_text('fn main(){ if cfg!(target_os="linux") {'
                                 'println!("cargo:rustc-link-arg=-Wl,--wrap=ioctl"); }}')
    (OUT / "Cargo.toml").write_text("""
[workspace]
[package]
name = "hid-reference"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "hid-reference"
path = "main.rs"
[features]
allocations = []
[dependencies]
before = { path = "before" }
after = { path = "after" }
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
    env = os.environ.copy()
    if args.fixture:
        env["CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER"] = shlex.join(
            ["umockdev-run", "-d", str(HERE / "devices.umockdev"), "--"])
        env["HID_FIXTURE"] = "1"
    subprocess.run(cmd + ["--", str(args.pairs)], cwd=ROOT, check=True, env=env)


if __name__ == "__main__":
    main()
