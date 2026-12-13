"""Paired BLE monitor replay. Only the isolated baseline uses btleplug."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / "target/ble-reference" / sys.platform
BASE = "44f7abb056e3357c31f687b440d95628dedce1a4"


def original(path):
    return subprocess.check_output(["git", "show", f"{BASE}:{path}"], cwd=ROOT).decode()


def prepare(name, old):
    folder = OUT / name
    (folder / "src").mkdir(exist_ok=True, parents=True)
    crate = Path("crates/deadlib-ble")
    if old:
        for path in ["Cargo.toml", "src/lib.rs", "src/platform.rs", "src/unsupported.rs"]:
            (folder / path).write_text(original((crate / path).as_posix()), encoding="utf-8")
    else:
        bindings = OUT / "deadlib-os/src/dbus.rs"
        bindings.parent.mkdir(exist_ok=True, parents=True)
        shutil.copyfile(ROOT / "crates/deadlib-os/src/dbus.rs", bindings)
        shutil.copytree(ROOT / crate / "src", folder / "src", dirs_exist_ok=True)
        shutil.copyfile(ROOT / crate / "Cargo.toml", folder / "Cargo.toml")
    manifest = folder / "Cargo.toml"
    manifest.write_text(manifest.read_text().replace('name = "deadlib-ble"', f'name = "{name}"'))
    with (folder / "src/lib.rs").open("a") as out:
        out.write("\npub use platform::{replay,cold,system};\n")
    platform = folder / "src/platform.rs"
    fixture = (HERE / ("before.rs" if old else "after.rs")).read_text()
    if old:
        # Use the actual receive and selection code from the pinned worker.
        source = platform.read_text(encoding="utf-8")
        # No hardware handles are needed to compare snapshot publication.
        platform.write_text(source.replace("fn publish_devices(shared: &Shared, devices: &HashMap<String, (String, Peripheral)>", "fn publish_devices<T>(shared: &Shared, devices: &HashMap<String, (String, T)>"), encoding="utf-8")
        loop = source[source.index("        while let Ok(event)"):source.index("        if should_scan &&")]
        fixture = fixture.replace("// RECEIVE", loop)
    with platform.open("a", encoding="utf-8") as out:
        out.write("\n" + (HERE / "fixture.rs").read_text() + fixture)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bluez-bench", action="store_true", help="measure Linux private D-Bus discovery")
    parser.add_argument("--bluez-test", action="store_true", help="Linux private D-Bus integration test")
    parser.add_argument("--pairs", type=int, default=32)
    parser.add_argument("--allocations", action="store_true")
    parser.add_argument("--baseline", action="store_true", help="compare two builds of the original")
    args = parser.parse_args()
    OUT.mkdir(exist_ok=True, parents=True)
    (OUT / "Cargo.lock").write_text(original("Cargo.lock"), encoding="utf-8")
    prepare("before", True)
    prepare("after", args.baseline)
    shutil.copyfile(HERE / ("integration.rs" if args.bluez_test else "main.rs"), OUT / "main.rs")
    for path in ["cycles.rs", "allocations.rs"]:
        shutil.copyfile(HERE.parent / "serial-reference" / path, OUT / path)
    (OUT / "Cargo.toml").write_text("""
[workspace]
[package]
name = "ble-reference"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "ble-reference"
path = "main.rs"
[features]
allocations = []
[dependencies]
before = {path = "before"}
after = {path = "after"}
[profile.release]
opt-level = 3
lto = true
panic = "abort"
""")
    cmd = ["cargo", "run", "--release", "--offline", "--manifest-path", str(OUT / "Cargo.toml")]
    if args.allocations:
        cmd.extend(["--features", "allocations"])
    if args.bluez_test or args.bluez_bench:
        # Use a private session for both processes, never the machine's system bus.
        mock = OUT / "bluez"
        subprocess.run(["cc", HERE / "bluez.c", "-lsystemd", "-o", mock], check=True)
        if args.bluez_bench:
            cmd.extend(["--",str(args.pairs),"bluez"])
        subprocess.run(["dbus-run-session", "--", sys.executable, __file__, "--private-bus", str(mock), *cmd], cwd=ROOT, check=True)
    else:
        subprocess.run(cmd + ["--", str(args.pairs)], cwd=ROOT, check=True)


def private_bus():
    env = dict(os.environ, DBUS_SYSTEM_BUS_ADDRESS=os.environ["DBUS_SESSION_BUS_ADDRESS"])
    with subprocess.Popen([sys.argv[2]], stdout=subprocess.PIPE, env=env) as mock:
        try:
            assert mock.stdout.readline() == b"ready\n"
            subprocess.run(sys.argv[3:], check=True, env=env)
        finally:
            mock.terminate()


if __name__ == "__main__":
    if sys.argv[1:2] == ["--private-bus"]:
        private_bus()
    else:
        main()
