"""Compare FreeBSD hidraw report code without requiring device ioctls."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / "target" / ("hidparser-reference-" + os.name)
BASE = "fc8c5bb86324102cdc569d1e6d02dc5493ee8325"
BACKEND = "crates/deadlib-input-native/src/backend"


def original(path):
    return subprocess.check_output(["git", "show", f"{BASE}:{path}"], cwd=ROOT).decode()


def section(text, start, end):
    return text[text.index(start):text.index(end, text.index(start))]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", action="store_true")
    parser.add_argument("--allocations", action="store_true")
    args = parser.parse_args()
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "Cargo.lock").write_text(original("Cargo.lock"))
    (OUT / "Cargo.toml").write_text("""
[workspace]
[package]
name = "hidparser-reference"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "hidparser-reference"
path = "main.rs"
[features]
allocations = []
[dependencies]
deadlib-platform = { path = "../../crates/deadlib-platform" }
hidparser = "=1.0.4"
[profile.release]
opt-level = 3
lto = true
panic = "abort"
""")
    # Keep the host clock deterministic. Use the actual cache and edge emitter.
    for side in ("old", "new"):
        path = f"{BACKEND}/hid_report_cache.rs"
        cache = original(path) if side == "old" or args.baseline else (ROOT / path).read_text()
        cache = cache.split("#[cfg(test)]")[0]
        cache = cache.replace('#[cfg(any(target_os = "freebsd", test))]', "")
        (OUT / f"{side}_cache.rs").write_text(cache)
    edges = section(original(f"{BACKEND}.rs"), "const DIRS:", "#[inline(always)]\npub fn emit_hat_axis_edges")
    (OUT / "edges.rs").write_text(edges)
    raw = original(f"{BACKEND}/hidraw.rs")
    old = """use super::{BackendHost, emit_dir_edges, old_cache::{HidReportCache, HidReportTime}};
use deadlib_platform::input::{PadCode, PadDir, PadEvent, PadId};
use hidparser::{Report, ReportField, VariableField, parse_report_descriptor};
"""
    old += section(raw, "const USAGE_PAGE_GENERIC_DESKTOP", "#[repr(C)]")
    old += section(raw, "struct ReportSpec {", "fn raw_device_name(")
    old += section(raw, "#[inline(always)]\nfn report_payload<", "pub fn run(")
    old += """
fn parse_reports(desc: &[u8]) -> Result<Vec<ReportSpec>, hidparser::report_descriptor_parser::ReportDescriptorError> {
    let parsed = parse_report_descriptor(desc)?;
""" + section(raw, "    let mut reports = Vec::new();", "    if reports.is_empty()") + """
    Ok(reports)
}
"""
    probe = (HERE / "probe.rs").read_text()
    (OUT / "old.rs").write_text(old + probe.replace("hid_report_cache", "old_cache"))
    if args.baseline:
        new = old
    else:
        new = (ROOT / BACKEND / "hid_controller.rs").read_text()
        shutil.copytree(ROOT / BACKEND / "hid_controller", OUT / "new", dirs_exist_ok=True)
    (OUT / "new.rs").write_text((new + "\n" + probe).replace("hid_report_cache", "new_cache"))
    for name in ("cycles.rs", "allocations.rs"):
        shutil.copyfile(HERE.parent / "serial-reference" / name, OUT / name)
    shutil.copyfile(HERE / "main.rs", OUT / "main.rs")
    cmd = ["cargo", "build", "--release", "--offline", "--manifest-path", str(OUT / "Cargo.toml")]
    if args.allocations:
        cmd.extend(["--features", "allocations"])
    subprocess.run(cmd, check=True, cwd=ROOT)


if __name__ == "__main__":
    main()
