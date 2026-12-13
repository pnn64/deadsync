"""Build the pinned and current Unix call sites in an isolated workspace."""
import argparse
from pathlib import Path
import re
import shutil
import subprocess

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / "target/unix-check"
BASE = "0c7c1be6211019e2a4f51879694395be115ab144"
INPUT = "crates/deadlib-input-native/src/backend"
LIGHTS = "crates/deadsync-lights/src"
UPDATER = "crates/deadsync-updater/src"


def between(text, start, end):
    i = text.index(start)
    return text[i:text.index(end, i + len(start))]


def function(text, start):
    return between(text, start, "\n}") + "\n}\n"


def side(old, assembly=False):
    def read(path):
        if old:
            return subprocess.check_output(["git", "show", f"{BASE}:{path}"], cwd=ROOT).decode()
        return (ROOT / path).read_text(encoding="utf-8")

    ev = read(f"{INPUT}/evdev/linux.rs")
    axis = read(f"{INPUT}/axis_fix.rs")
    lit = read(f"{LIGHTS}/litboard.rs")
    cli = read(f"{UPDATER}/cli.rs")
    action = read(f"{UPDATER}/action.rs")
    imports = "" if old else "use crate::tty;\n"
    text = imports + """use std::{io, fs::File, os::fd::AsRawFd, mem::{size_of, MaybeUninit}};
"""
    text += function(lit, "fn configure_serial(file: &File)")
    text += function(cli, "fn process_exists(")
    exit_call = "libc::_exit" if old else "crate::unix::_exit"
    assert exit_call + "(0)" in action
    text += f"pub fn immediate_exit() -> ! {{ unsafe {{ {exit_call}(0) }} }}\n"
    text += """
#[inline(never)]
pub fn exists(pid: u32) -> bool { process_exists(pid) }

#[inline(never)]
pub fn serial(file: &File) -> Option<i32> {
    configure_serial(file).err().and_then(|e| e.raw_os_error())
}
#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::ffi::c_void;
    unsafe extern "C" { fn read(fd: i32, buf: *mut c_void, count: usize) -> isize; }
    // Keep diagnostics disabled and watch a temporary directory on both sides.
    macro_rules! debug { ($($t:tt)*) => {} }
    macro_rules! warn { ($($t:tt)*) => {} }
    const INPUT_PATH: &[u8] = b".\\0";
    const POLLIN: i16 = 1;
"""
    if not old:
        text += "use crate::{sys, host_time};\n"
    text += between(ev, "const INOTIFY_MASK", "type UdevCtxHandle")
    text += function(ev, "struct InotifyWatch")
    text += "#[repr(C)]\n" + function(ev, "struct PollFd")
    text += "#[repr(C)]\n" + function(ev, "struct InputAbsInfo")
    text += between(axis, "pub(super) struct AxisRange", "    /// Match ITGmania") + "}\n"
    text += between(ev, "const fn iow(", "fn axis_range(") + function(ev, "fn axis_range(")
    text += between(ev, "impl InotifyWatch {", "impl UdevContext {")
    text += function(ev, "fn configure_evdev_clock(")
    text += (HERE / "watch.rs").read_text()
    text += "}\n#[cfg(target_os = \"linux\")] pub use linux::*;\n"
    if assembly:
        # Keep exported pairs in one codegen unit for cross-target comparison.
        label = "old" if old else "new"
        text += freebsd(read)
        for name in ("serial", "exists", "immediate_exit", "raw_device_info",
                     "devd_open", "configure_socket", "configure_evdev_clock", "ioctl_read_buffer"):
            marker = f"fn {name}("
            if name in ("serial", "exists", "immediate_exit"):
                marker = "pub " + marker
            index = text.rindex(marker)
            text = text[:index] + f'#[unsafe(export_name = "{label}_{name}")]\n' + text[index:]
    return text.replace("deadlib_platform::host_time::", "host_time::")


def freebsd(read):
    devd = read(f"{INPUT}/devd.rs")
    hid = read(f"{INPUT}/hidraw.rs")
    ev = read(f"{INPUT}/evdev/freebsd.rs")
    # Use real call sites. Omit logging and keep the two ioctl encodings separate.
    return """
#[cfg(target_os = "freebsd")]
mod bsd {
    use crate::{host_time,sys};
    macro_rules! debug { ($($t:tt)*) => {} }
    macro_rules! warn { ($($t:tt)*) => {} }
    fn devd_open() -> bool { DevdWatch::new().is_some() }
""" + devd.replace("use deadlib_log::warn;", "").replace("use crate::backend::unix_abi as sys;", "") + """
    mod hid {
        use super::sys;
        use std::{ffi::c_void, os::fd::AsRawFd};
""" + between(hid, "const HID_MAX_DESCRIPTOR_SIZE:", "struct Dev {") + function(hid, "fn raw_device_info(") + """
    }
    use std::os::fd::AsRawFd;
""" + between(ev, "const IOC_OUT:", "#[repr(C)]") + function(ev, "const fn ioc(") + \
        between(ev, "const EVIOCSCLOCKID:", "#[inline(always)]") + \
        function(ev, "fn configure_evdev_clock(") + function(ev, "fn ioctl_read_buffer(") + "}\n"


def compare_assembly(path, target):
    asm = path.read_text()

    def body(symbol):
        # LLVM numbers basic blocks and ARM64 linker optimization hints
        # across the entire module. Keep references within a function distinct.
        block = asm.split(symbol + ":\n", 1)[1].split("\n\n", 1)[0]
        block = re.split(r"\n\.?Lfunc_end|\n\t\.(?:cfi_endproc|globl|section|subsections)", block)[0]
        labels = {}
        block = re.sub(r"\bLloh\d+\b", lambda m: f"Lloh{labels.setdefault(m[0], len(labels))}", block)
        return re.sub(r"LBB\d+_", "LBB_", block)

    names = re.findall(r"^_?old_(\w+):", asm, re.M)
    expected = 8 if "freebsd" in target else 3
    if len(names) != expected:
        raise ValueError(f"expected {expected} assembly pairs, found {names}")
    for name in names:
        if body("old_" + name) != body("new_" + name):
            raise ValueError(f"{target} assembly differs for {name} in {path}")
    print(f"{target}: {len(names)} assembly pairs match")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", action="store_true")
    parser.add_argument("--allocations", action="store_true")
    parser.add_argument("--target")
    parser.add_argument("--assembly", action="store_true")
    args = parser.parse_args()
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "Cargo.toml").write_text("""
[workspace]
[package]
name = "unix-reference"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "unix-reference"
path = "main.rs"
[features]
baseline = []
abi-only = []
allocations = []
[dependencies]
libc = "=0.2.191"
[profile.release]
opt-level = 3
lto = true
codegen-units = 1
panic = "abort"
""")
    for name in ("cycles.rs", "allocations.rs"):
        shutil.copyfile(HERE.parent / "serial-reference" / name, OUT / name)
    for name in ("main.rs", "abi.rs"):
        shutil.copyfile(HERE / name, OUT / name)
    shutil.copyfile(ROOT / "crates/deadlib-os/src/host_time.rs", OUT / "host_time.rs")
    if not args.baseline:
        for path, name in [(f"{INPUT}/unix_abi.rs", "sys"),
                           (f"{LIGHTS}/litboard/tty.rs", "tty"),
                           (f"{UPDATER}/unix.rs", "unix")]:
            shutil.copyfile(ROOT / path, OUT / f"{name}.rs")
    if args.assembly:
        if not args.target or not ("freebsd" in args.target or "apple-darwin" in args.target):
            parser.error("--assembly requires a FreeBSD or macOS target")
        with (OUT / "Cargo.toml").open("a") as out:
            out.write('[lib]\npath = "assembly.rs"\n')
        (OUT / "assembly.rs").write_text("""#![allow(dead_code, unused_imports, unused_variables)]
mod old;
mod new;
mod unix;
mod tty;
mod abi;
#[cfg(target_os = "freebsd")]
mod host_time;
#[cfg(target_os = "freebsd")]
mod sys;
""")
        (OUT / "old.rs").write_text(side(True, True))
        (OUT / "new.rs").write_text(side(False, True))
        asm = OUT / f"{args.target}.s"
        subprocess.run(["cargo", "rustc", "--lib", "--release", "--offline",
                        "--target", args.target, "--", f"--emit=asm={asm}"], cwd=OUT, check=True)
        compare_assembly(asm, args.target)
        return
    (OUT / "old.rs").write_text(side(True))
    (OUT / "new.rs").write_text(side(args.baseline))
    cmd = ["cargo", "check" if args.target else "build", "--release", "--offline"]
    if args.target:
        cmd.extend(["--target", args.target, "--features", "abi-only"])
    if args.baseline:
        cmd.extend(["--features", "baseline"])
    if args.allocations:
        cmd.extend(["--features", "allocations"])
    subprocess.run(cmd, check=True, cwd=OUT)


if __name__ == "__main__":
    main()
