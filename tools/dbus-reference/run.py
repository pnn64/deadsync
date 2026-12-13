"""Compare the Unix folder chooser against the locked dbus crate on a private bus."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / "target/dbus-reference"
BASE = "2e097e8fc7070c59d1855502bb1d5bc8ccce5c45"
SRC = "crates/deadlib-platform/src/folder_dialog"


def original(path):
    return subprocess.check_output(["git", "show", f"{BASE}:{path}"], cwd=ROOT).decode()


def prepare():
    OUT.mkdir(exist_ok=True, parents=True)
    (OUT / "Cargo.lock").write_text(original("Cargo.lock"))
    (OUT / "Cargo.toml").write_text("""
[workspace]
[package]
name = "dbus-reference"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "dbus-reference"
path = "main.rs"
[features]
allocations = []
baseline = []
[dependencies]
dbus = "=0.9.12"
[profile.release]
opt-level = 3
lto = true
panic = "abort"
""")
    for name in ("cycles.rs", "allocations.rs"):
        shutil.copyfile(HERE.parent / "serial-reference" / name, OUT / name)
    for name in ("main.rs", "service.rs"):
        shutil.copyfile(HERE / name, OUT / name)
    shutil.copyfile(ROOT / SRC / "unix/file_uri.rs", OUT / "file_uri.rs")
    shutil.copyfile(ROOT / "crates/deadlib-os/src/dbus.rs", OUT / "shared.rs")
    old = original(SRC + "/unix.rs")
    error = original(SRC + ".rs")
    code = error[error.index("#[derive(Debug)]"):error.index("/// Blocks until")]
    code += old[old.index("fn validate_path"):old.index("fn zenity_folder")]
    (OUT / "common.rs").write_text(code)
    # Copy the old portal call and parser verbatim. Replay also isolates the
    # options and method message construction without waiting for a service.
    code = old[old.index("use dbus::"):old.index("use file_uri::")]
    code += "use super::{DialogError, path_from_uri};\n"
    code += "use std::{path::PathBuf, sync::atomic::{AtomicU64, Ordering}, time::Duration};\n"
    code += old[old.index("const PORTAL"):old.index("pub(super) fn pick_folder")]
    code += "pub(super) " + old[old.index("fn portal_folder"):old.index("fn validate_path")]
    code += "pub(super) fn build(title: &str) {\n"
    code += old[old.index("    let token"):old.index("    // Subscribe")]
    code += """
    let msg = dbus::Message::new_method_call(PORTAL, DESKTOP_PATH,
        "org.freedesktop.portal.FileChooser", "OpenFile").unwrap().append3("", title, options);
    std::hint::black_box(msg);
}
pub(super) fn decoder(data:&[u8]) -> impl Fn() -> super::Selection {
    let msg=dbus::Message::demarshal(data).unwrap();
    move || parse_response(&msg)
}
"""
    (OUT / "old.rs").write_text(code)
    code = (ROOT / SRC / "unix/portal.rs").read_text()
    code = code.replace("../../../../deadlib-os/src/dbus.rs", "shared.rs")
    (OUT / "native.rs").write_text(code + (HERE / "replay.rs").read_text())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pairs", type=int, default=32)
    parser.add_argument("--allocations", action="store_true")
    parser.add_argument("--baseline", action="store_true")
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--check", action="store_true")
    modes.add_argument("--live-only", action="store_true")
    parser.add_argument("--cpu", type=int)
    args = parser.parse_args()
    prepare()
    cmd = ["cargo", "build", "--release", "--offline", "--manifest-path", str(OUT / "Cargo.toml")]
    if args.allocations:
        cmd.extend(["--features", "allocations"])
    if args.baseline:
        cmd.extend(["--features", "baseline"])
    subprocess.run(cmd, check=True, cwd=ROOT)
    target = Path(os.environ.get("CARGO_TARGET_DIR", OUT / "target"))
    exe = (target / "release/dbus-reference").resolve()
    mode = "check" if args.check else "live" if args.live_only else "measure"
    subprocess.run(["dbus-run-session", "--", sys.executable, __file__, "--private",
                    str(exe), str(args.pairs), mode,
                    str(args.cpu)], check=True)


def private():
    exe, pairs, mode, cpu = sys.argv[2:]
    client = [exe, pairs, mode]
    if cpu != "None":
        client = ["taskset", "-c", cpu, *client]
    with subprocess.Popen([exe, "service"], stdout=subprocess.PIPE) as mock:
        try:
            assert mock.stdout.readline() == b"ready\n"
            subprocess.run(client, check=True, timeout=300)
        finally:
            mock.terminate()


if __name__ == "__main__":
    if sys.argv[1:2] == ["--private"]:
        private()
    else:
        main()
