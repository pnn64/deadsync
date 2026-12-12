"""Compare the internal SMX controller with the last SDK build outside the workspace."""
import argparse
from pathlib import Path
import shutil
import subprocess
import sys

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / "target/smx-reference" / sys.platform
BASE = "1ba90708550d30c712c01eab919d404ab468c75c"
SMX = "crates/deadsync-smx"


def original(path):
    return subprocess.check_output(["git", "show", f"{BASE}:{path}"], cwd=ROOT).decode()


def export(folder, name, extra):
    with (folder / name).open("a", encoding="utf-8") as file:
        file.write("\n" + extra + "\n")


def prepare(name, old):
    package = OUT / name
    src = package / "src"
    code = src if old else src / "controller"
    code.mkdir(exist_ok=True, parents=True)
    lib = "lib.rs" if old else "mod.rs"
    if old:
        paths = subprocess.check_output(["git", "ls-tree", "-r", "--name-only", BASE, SMX + "/sdk/src"],
                                        cwd=ROOT).decode().splitlines()
        for path in paths:
            (code / Path(path).name).write_text(original(path), encoding="utf-8")
        manifest = original(SMX + "/sdk/Cargo.toml")
        manifest = manifest.replace("rustmaniax-sdk", name).replace("../../deadlib-", "../../../../crates/deadlib-")
        # Expose the exact LED packing portion before scheduling and device locks.
        manager = (code / "manager.rs").read_text(encoding="utf-8")
        start = manager.index("    let bytes_per_pad =", manager.index("fn set_lights_inner("))
        end = manager.index("    // Rate limiting: replace", start)
        pack = manager[start:end].replace("return;", "unreachable!();")
        export(code, "manager.rs", """
pub fn pack_lights(light_data:&[u8], pads:[bool;2])->([[[u8;256];2];3],[[usize;2];3]){
""" + pack + " (cmds,cmd_lens)\n}")
    else:
        for path in (ROOT / SMX / "src/controller").glob("*.rs"):
            shutil.copyfile(path, code / path.name)
        shutil.copyfile(ROOT / SMX / "src/gifs.rs", src / "gifs.rs")
        panels = (ROOT / SMX / "src/panels.rs").read_text(encoding="utf-8")
        constants = "\n".join(line for line in panels.splitlines()
                              if line.startswith(("pub const PANELS:", "pub const LEDS_PER_PANEL:")))
        (src / "lib.rs").write_text("#![allow(dead_code, unused_imports)]\nmod controller;\nmod gifs;\nmod panels {\n"
                                    + constants + "\n}\npub use controller::*;\n", encoding="utf-8")
        manifest = f'[package]\nname="{name}"\nversion="0.0.0"\nedition="2024"\n[dependencies]\n'
        for dep in ["hid", "log", "image-io", "hash", "collection"]:
            features = {"hid": ', features=["macos-shared-device"]', "hash": ', features=["std"]'}.get(dep, "")
            manifest += f'deadlib-{dep} = {{ path="../../../../crates/deadlib-{dep}"{features} }}\n'
    (package / "Cargo.toml").write_text(manifest, encoding="utf-8")
    if not old:
        export(code, lib, "pub use lights::AnimationState;")
    export(code, lib, """
pub use protocol::{build_command_packets, parse_report6, PacketReassembler};
pub use connection::{bench_poll, bench_serial};
pub use device::SmxDevice;
pub use manager::bench_pack;
""")
    export(code, "manager.rs", """
pub fn bench_pack(data:&[u8], pads:[bool;2])->([[[u8;256];2];3],[[usize;2];3]){
    pack_lights(data,pads)
}
""")
    export(code, "device.rs", """
impl SmxDevice {
    pub fn bench_config(&mut self, data:&[u8])->&[u8]{
        self.handle_config_packet(data);
        """ + ("bytemuck::bytes_of(&self.config)" if old else "self.config.as_bytes()") + """
    }
}
""")
    export(code, "connection.rs", """
pub fn bench_serial(data:&[u8])->String{parse_device_info(data).serial}
pub fn bench_poll(device:Box<dyn HidDevice>)->PollHandle{
    PollHandle{device,shared:Arc::new(SharedState::new()),input_callback:None}
}
""")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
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
    (OUT / "Cargo.toml").write_text("""
[workspace]
[package]
name = "smx-reference"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "smx-reference"
path = "main.rs"
[features]
allocations = []
[dependencies]
before = {path="before"}
after = {path="after"}
image = {version="=0.25.10", default-features=false, features=["gif"]}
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
    assets = subprocess.check_output(["git", "ls-files", "assets/smx-pad-lights/*.gif"],
                                     cwd=ROOT).decode().splitlines()
    subprocess.run(cmd + ["--", str(args.pairs), *assets], cwd=ROOT, check=True)


if __name__ == "__main__":
    main()
