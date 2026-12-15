"""Build the real Objective-C and Rust AppKit paths into a paired Mac probe."""
import argparse
from pathlib import Path
import shutil
import subprocess

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / "target/appkit-native"
BASE = "1877239a7dee7f70585a7b0b344d371bec1da981"
DESKTOP = "deadlib-window/src/backend/desktop"


def build(reference, rust_heap):
    OUT.mkdir(parents=True, exist_ok=True)
    objects = []
    def original(path, name):
        dst = OUT / name
        if reference:
            shutil.copyfile(reference / "crates" / path, dst)
        else:
            dst.write_bytes(subprocess.check_output(
                ["git", "show", f"{BASE}:crates/{path}"], cwd=ROOT))
        return dst

    original("deadlib-platform/src/folder_dialog/macos.rs", "old_folder.rs")
    original("deadlib-platform/src/app_icon.rs", "old_icon.rs")
    for path in ["deadlib-platform/src/appkit.m", f"{DESKTOP}/native.h", f"{DESKTOP}/appkit.m",
                 "deadlib-render/src/opengl/cgl.m",
                 "deadlib-render-backend-software/src/surface/macos.m"]:
        platform = path == "deadlib-platform/src/appkit.m"
        src = original(path, "platform.m" if platform else Path(path).name)
        if platform:
            # Never display a panel. Only the two panel boundary calls are
            # replaced. Both sides configure the same real, retained panel.
            body = src.read_text().replace("[NSOpenPanel openPanel]", "probe_panel()")
            body = body.replace("[panel runModal]", "probe_cancel(panel)")
            assert "runModal" not in body and "probe_panel()" in body
            src.write_text(body.replace("extern void deadlib_selected_path", """
extern NSOpenPanel *probe_panel(void);
extern NSInteger probe_cancel(NSOpenPanel *);
extern void deadlib_selected_path"""))
        if src.suffix == ".m":
            obj = src.with_suffix(".o")
            subprocess.run(["clang", "-O3", "-fobjc-arc", "-fblocks", "-fomit-frame-pointer",
                            "-c", src, "-o", obj], check=True)
            objects.extend(["-C", f"link-arg={obj}"])

    # Use the production layouts, callbacks and method bodies. Only the
    # consumer of the window events is replaced by a recording sink.
    crates = ROOT / "crates"
    platform = crates / "deadlib-platform/src"
    shutil.copyfile(platform / "app_icon.rs", OUT / "new_icon.rs")
    folder = (platform / "folder_dialog/macos.rs").read_text()
    folder = folder.replace('msg!(class!(NSOpenPanel), "openPanel"; Id)', 'crate::probe_panel()')
    folder = folder.replace('msg!(panel, "runModal"; isize)', 'crate::probe_cancel(panel)')
    assert "runModal" not in folder and "probe_panel()" in folder
    (OUT / "new_folder.rs").write_text(folder)
    desktop = crates / DESKTOP
    source = (desktop / "native.rs").read_text()
    layout = source[source.index("const CLOSE:"):source.index("mod unix;")]
    layout = layout[:layout.rindex("#[cfg")].replace("pub(super)", "pub(crate)")
    (OUT / "layout.rs").write_text(layout)
    shutil.copytree(desktop / "native/appkit", OUT / "desktop", dirs_exist_ok=True)
    shutil.copyfile(desktop / "native/appkit.rs", OUT / "desktop.rs")
    for path in ("deadlib-platform/src/appkit.rs", "deadlib-render/src/opengl/cgl/drawable.rs",
                 "deadlib-render-backend-software/src/surface/macos/layer.rs"):
        shutil.copyfile(crates / path, OUT / Path(path).name)
    shutil.copyfile(HERE / "macos.rs", OUT / "main.rs")
    extra = []
    output = "probe"
    if rust_heap:
        shutil.copyfile(HERE.parent / "serial-reference/allocations.rs", OUT / "allocations.rs")
        extra = ["--cfg", "rust_heap"]
        output = "probe-rust-heap"
    subprocess.run(["rustc", "--edition=2024", "-O", "-C", "panic=abort",
                    "-C", "lto=fat", "main.rs", *extra, *objects, "-o", output], cwd=OUT, check=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference", type=Path, help="directory containing a checkout of " + BASE)
    parser.add_argument("--rust-heap", action="store_true", help="build the Rust allocation counter separately")
    args = parser.parse_args()
    build(args.reference, args.rust_heap)
