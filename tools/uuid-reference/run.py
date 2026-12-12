"""Compare UUID identity paths with the pinned game and lockfile, outside the workspace."""
import argparse
from pathlib import Path
import shutil
import subprocess
import sys

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / "target/uuid-reference" / sys.platform
BASE = "812c6fc5f3dbdf0d9f1395c501df33a7c48a384f"


def original(path):
    return subprocess.check_output(["git", "show", f"{BASE}:{path}"], cwd=ROOT).decode()


def profile(source):
    # Compile the exact production generators without unrelated game dependencies.
    start = source.index("pub fn generate_profile_guid()")
    namespace = source.index("const ITGMANIA_GUID_NAMESPACE:")
    derived = source.index("pub fn profile_guid_from_itgmania_guid(")
    return (source[start:source.index("\n}", start) + 2] + "\n"
            + source[namespace:source.index("\n}", derived) + 2] + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", help="optional native or Windows 7 Rust target triple")
    parser.add_argument("--pairs", type=int, default=32)
    parser.add_argument("--allocations", action="store_true")
    parser.add_argument("--baseline", action="store_true", help="compare two builds of the original")
    args = parser.parse_args()
    OUT.mkdir(exist_ok=True, parents=True)
    (OUT / "Cargo.lock").write_text(original("Cargo.lock"), encoding="utf-8")
    path = "crates/deadsync-profile/src/lib.rs"
    old = profile(original(path))
    new = old if args.baseline else profile((ROOT / path).read_text(encoding="utf-8"))
    (OUT / "before.rs").write_text(old, encoding="utf-8")
    (OUT / "after.rs").write_text(new, encoding="utf-8")
    for path in ["cycles.rs", "allocations.rs"]:
        shutil.copyfile(HERE.parent / "serial-reference" / path, OUT / path)
    shutil.copyfile(HERE / "main.rs", OUT / "main.rs")
    native = '' if args.baseline else 'deadlib-uuid = { path = "../../../crates/deadlib-uuid" }'
    (OUT / "Cargo.toml").write_text("""
[workspace]
[package]
name = "uuid-reference"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "uuid-reference"
path = "main.rs"
[features]
allocations = []
baseline = []
[dependencies]
uuid = { version = "=1.29.3", features = ["v4", "v5"] }
""" + native + """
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
    for feature in ["allocations", "baseline"]:
        if getattr(args, feature):
            cmd.extend(["--features", feature])
    subprocess.run(cmd + ["--", str(args.pairs)], cwd=ROOT, check=True)


if __name__ == "__main__":
    main()
