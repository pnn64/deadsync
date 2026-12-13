"""Build the isolated winres reference and compare Windows build-host resources."""
import argparse
import os
from pathlib import Path
import shutil
import struct
import subprocess
import tomllib

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / "target/winres-check"
BASE = "fcfa27ca81d494b9cc2504c57911a498d91533f5"
ICON = Path("assets/graphics/icon/icon.ico")


def build(version, allocations):
    (OUT / "Cargo.toml").write_text(f"""
[workspace]
[package]
name = "deadsync"
version = "{version}"
edition = "2024"
publish = false
[[bin]]
name = "resource-probe"
path = "../../tools/winres-reference/main.rs"
[dependencies]
winres = "=0.1.12"
[features]
allocations = []
[profile.release]
lto = true
codegen-units = 1
panic = "abort"
""", encoding="utf-8")
    cmd = ["cargo", "build", "--release", "--offline", "--manifest-path", OUT / "Cargo.toml",
           "--target-dir", OUT / "target"]
    if allocations:
        cmd.extend(["--features", "allocations"])
    subprocess.run(cmd, check=True, cwd=ROOT)
    return OUT / "target/release/resource-probe.exe"


def canonical(script):
    # The reference randomizes both dictionaries. Only disregard order
    # within each dictionary, preserving every other line and value.
    lines = script.splitlines()
    for start, end in [(2, lines.index("{")),
                       (lines.index('BLOCK "000004b0"') + 2, lines.index("}"))]:
        lines[start:end] = sorted(lines[start:end])
    return lines


def align(n):
    return (n + 3) & ~3


def version_info(data, offset=0):
    # VERSIONINFO length includes padding between children. Text values
    # count UTF-16 code units, binary values count bytes.
    size, length, kind = struct.unpack_from("<HHH", data, offset)
    assert size >= 8 and offset + size <= len(data)
    start = offset + 6
    end = next(i for i in range(start, offset + size, 2) if data[i:i+2] == b"\0\0")
    key = data[start:end].decode("utf-16le")
    start = align(end + 2)
    end = start + length * (2 if kind == 1 else 1)
    children = []
    pos = align(end)
    while pos < offset + size:
        children.append(version_info(data, pos))
        pos = align(pos + struct.unpack_from("<H", data, pos)[0])
    return key, kind, data[start:end], sorted(children)


def resources(data):
    # rc.exe writes a .res stream even though MSVC links it as resource.lib.
    result = []
    pos = 0
    while pos < len(data):
        length, header, tag, kind = struct.unpack_from("<IIHH", data, pos)
        assert tag == 0xffff and header >= 32
        start = pos + header
        payload = data[start:start+length]
        assert len(payload) == length
        result.append((data[pos+4:start], version_info(payload) if kind == 16 else payload))
        pos = align(start + length)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--allocations", action="store_true")
    parser.add_argument("--pairs", type=int, default=0)
    args = parser.parse_args()
    fixture = OUT / "reference package"
    (fixture / ICON.parent).mkdir(parents=True, exist_ok=True)
    shutil.copyfile(ROOT / ICON, fixture / ICON)
    original = subprocess.check_output(["git", "show", f"{BASE}:Cargo.toml"], cwd=ROOT)
    (fixture / "Cargo.toml").write_bytes(original)
    version = tomllib.loads((ROOT / "Cargo.toml").read_text("utf-8"))["workspace"]["package"]["version"]
    major, minor, patch = version.split("+")[0].split("-")[0].split(".")
    exe = build(version, args.allocations)
    env = dict(os.environ, CARGO_PKG_VERSION=version, CARGO_PKG_NAME="deadsync",
               CARGO_PKG_VERSION_MAJOR=major, CARGO_PKG_VERSION_MINOR=minor,
               CARGO_PKG_VERSION_PATCH=patch, CARGO_MANIFEST_DIR=str(fixture),
               CARGO_CFG_TARGET_ENV="msvc")
    output = OUT / "resource output"
    output.mkdir(exist_ok=True)
    env["OUT_DIR"] = str(output)

    def verify(mode):
        lines = subprocess.check_output([exe, mode], cwd=fixture, env=env).splitlines()
        for suffix in ["rc", "lib"]:
            shutil.copyfile(output / f"resource.{suffix}", OUT / f"{mode}.{suffix}")
        directives = [line for line in lines if line.startswith((b"cargo:", b"Selected RC path:"))]
        assert len(directives) == 4, directives
        return (directives, canonical((output / "resource.rc").read_text("utf-8")),
                resources((output / "resource.lib").read_bytes()))

    old, new = verify("old"), verify("new")
    assert old == new
    for mode in ["old", "new"]:
        failed = subprocess.run([exe, mode], cwd=OUT, env=env, capture_output=True)
        assert failed.returncode and b"missing Windows icon file:" in failed.stderr
    if args.pairs or args.allocations:
        result = subprocess.check_output([exe, str(args.pairs)], cwd=fixture, env=env)
        for line in result.splitlines():
            if line.startswith((b"prepare,", b"embed,")):
                print(line.decode("ascii"))


if __name__ == "__main__":
    main()
