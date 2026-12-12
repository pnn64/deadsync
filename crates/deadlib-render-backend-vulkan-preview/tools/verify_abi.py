"""Compare every generated C-layout structure/union against SDK headers.

Developer-only verification; no Cargo/build dependency.
Run in a matching Visual Studio developer prompt on Windows, or with cc
and rustc on Linux. Optionally select --target i686-pc-windows-msvc from an
x86 VS prompt to check the 32-bit structure layouts.
"""
import argparse
import os
import pathlib
import re
import shutil
import subprocess
import tempfile

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("include", type=pathlib.Path)
    parser.add_argument("--cc", default="cl" if os.name == "nt" else "cc")
    parser.add_argument("--rustc", default="rustc")
    parser.add_argument("--target")
    parser.add_argument("--scene-xml", type=pathlib.Path,
                        help="Check the typed game scene bindings using this SDK registry")
    args = parser.parse_args()
    source = pathlib.Path(__file__).resolve().parents[1] / "src" / "vk.rs"
    if args.scene_xml:
        from generate_vk import registry, vulkan
        types, _, _, _ = registry(args.scene_xml)
        source = source.parents[2] / "deadlib-render-backend-vulkan/src/vk.rs"
        generated = source.with_suffix("") / "generated.rs"
        code = generated.read_text(encoding="utf-8")
        structs = []
        for name, body in re.findall(r"pub\(crate\) (?:struct|union) (\w+)(?:<'a>)?\s*\{([^}]+)\}", code):
            c_fields = [m.findtext("name") for m in types["Vk"+name].findall("member") if vulkan(m)]
            rs_fields = re.findall(r"pub (\w+):", body)
            structs.append(("Vk" + name, name, list(zip(c_fields, rs_fields, strict=True))))
    else:
        code = source.read_text(encoding="utf-8")
        structs = [(name, name, [(f.rstrip("_"), f) for f in re.findall(r"pub\(crate\) (\w+):", fields)])
                   for name, fields in re.findall(r"pub\(crate\) (?:struct|union) (Vk\w+)\s*\{([^}]+)\}", code)
                   if name != "VkAllocationCallbacks"]
    assert structs
    skip = ("VkWin32SurfaceCreateInfoKHR",) if os.name != "nt" else (
        "VkXlibSurfaceCreateInfoKHR", "VkXcbSurfaceCreateInfoKHR", "VkWaylandSurfaceCreateInfoKHR")
    structs = [row for row in structs if row[0] not in skip]
    c = ["#include <stdio.h>", "#include <stddef.h>",
         "#define VK_USE_PLATFORM_WIN32_KHR" if os.name == "nt" else
         "#define VK_USE_PLATFORM_XLIB_KHR\n#define VK_USE_PLATFORM_WAYLAND_KHR",
         "#define VK_USE_PLATFORM_METAL_EXT\n#define VK_USE_PLATFORM_ANDROID_KHR" if args.scene_xml else "",
         "#define VK_USE_PLATFORM_XCB_KHR" if args.scene_xml and os.name != "nt" else "",
         "#include <vulkan/vulkan.h>", "int main(void) {"]
    rust = ['#[path = "vk.rs"] mod vk;', "use vk::*;", "fn main() {"]
    count = 0
    for name, rs, fields in structs:
        c.append(f'printf("{name} %zu %zu\\n", sizeof({name}), (size_t)_Alignof({name}));')
        rust.append(f'println!("{name} {{}} {{}}", size_of::<{rs}>(),align_of::<{rs}>());')
        for field, rust_field in fields:
            c.append(f'printf("{name}.{field} %zu\\n", offsetof({name}, {field}));')
            rust.append(f'println!("{name}.{field} {{}}", core::mem::offset_of!({rs},{rust_field}));')
            count += 1
    c.append("return 0;}")
    rust.append("}")
    with tempfile.TemporaryDirectory(prefix="vulkan-preview-abi-") as tmp:
        root = pathlib.Path(tmp)
        (root / "probe.c").write_text("\n".join(c), encoding="utf-8")
        (root / "probe.rs").write_text("\n".join(rust), encoding="utf-8")
        shutil.copyfile(source, root / "vk.rs")
        if args.scene_xml:
            (root / "vk").mkdir()
            shutil.copyfile(generated, root / "vk/generated.rs")
        inc = args.include.resolve()
        ext = ".exe" if os.name == "nt" else ""
        cc = ["cl", "/nologo", "/std:c11", f"/I{inc}", "probe.c", f"/Fe:c-probe{ext}"] if args.cc == "cl" else [
            args.cc, "-std=c11", "-I", str(inc), "probe.c", "-o", f"c-probe{ext}"]
        subprocess.run(cc, cwd=root, check=True)
        rc = [args.rustc, "--edition=2024", "probe.rs", "-o", f"rust-probe{ext}"]
        if args.target:
            rc += ["--target", args.target]
        subprocess.run(rc, cwd=root, check=True)
        c_lines = subprocess.check_output([str(root / f"c-probe{ext}")], text=True).splitlines()
        r_lines = subprocess.check_output([str(root / f"rust-probe{ext}")], text=True).splitlines()
        if c_lines != r_lines:
            for left, right in zip(c_lines, r_lines):
                if left != right:
                    print("C:", left, "Rust:", right)
            raise SystemExit("Vulkan ABI mismatch")
    print(f"Verified {len(structs)} structures/unions and {count} field offsets against SDK headers")

if __name__ == "__main__":
    main()
