"""Differential and paired performance tests for the Unix folder portal."""
import argparse
from pathlib import Path
import shutil
import subprocess

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / "target/url-reference"
SRC = "crates/deadlib-platform/src/folder_dialog"
BASE = "aef4b12977a0932ecfc4439fa3ef5ef29c88ce39"


def original(path):
    return subprocess.check_output(["git", "show", f"{BASE}:{path}"], cwd=ROOT).decode()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pairs", type=int, default=32)
    parser.add_argument("--allocations", action="store_true")
    parser.add_argument("--baseline", action="store_true")
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    OUT.mkdir(exist_ok=True, parents=True)
    (OUT / "Cargo.lock").write_text(original("Cargo.lock"))
    for name in ("cycles.rs", "allocations.rs"):
        shutil.copyfile(HERE.parent / "serial-reference" / name, OUT / name)
    shutil.copyfile(HERE / "main.rs", OUT / "main.rs")
    old = original(SRC + "/unix.rs")
    error = original(SRC + ".rs")
    code = error[error.index("#[derive(Debug)]"):error.index("/// Blocks until")]
    code += old[old.index("fn path_from_uri"):old.index("fn zenity_folder")]
    (OUT / "reference.rs").write_text(code)
    if not args.baseline:
        shutil.copyfile(ROOT / SRC / "unix/file_uri.rs", OUT / "file_uri.rs")
    dependency = next(line for line in original("crates/deadlib-platform/Cargo.toml").splitlines()
                      if line.startswith("url ="))
    (OUT / "Cargo.toml").write_text("""
[workspace]
[package]
name = "url-reference"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "url-reference"
path = "main.rs"
[features]
allocations = []
baseline = []
[dependencies]
""" + dependency + """
[profile.release]
opt-level = 3
lto = true
panic = "abort"
""")
    cmd = ["cargo", "run", "--bin", "url-reference", "--release", "--offline", "--manifest-path", str(OUT / "Cargo.toml")]
    if args.allocations:
        cmd.extend(["--features", "allocations"])
    if args.baseline:
        cmd.extend(["--features", "baseline"])
    subprocess.run(cmd + ["--", str(args.pairs), "check" if args.check else "measure"],
                   cwd=ROOT, check=True)


if __name__ == "__main__":
    main()
