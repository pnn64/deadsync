"""Isolate optimized x86_64 Darwin wrapper code for measurements on Linux."""
from pathlib import Path
import argparse
import re
import shutil
import subprocess

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / "target/appkit-check"
BASE = "f88f3f4f3"


def reference():
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "Cargo.lock").write_bytes(subprocess.check_output(
        ["git", "show", f"{BASE}:Cargo.lock"], cwd=ROOT))
    shutil.copyfile(HERE / "Cargo.toml.in", OUT / "Cargo.toml")
    shutil.copyfile(HERE / "reference.rs", OUT / "reference.rs")
    subprocess.run(["cargo", "rustc", "--release", "--offline", "--target",
                    "x86_64-apple-darwin", "--lib", "--target-dir", str(OUT / "target"),
                    "--", "--emit=asm"], cwd=OUT, check=True)


def section(path, start, end):
    # Keep the historical objc2 vs Clang comparison reproducible.
    source = subprocess.check_output(
        ["git", "show", f"1877239a7:crates/{path}"], cwd=ROOT, text=True)
    i = source.index(start)
    return source[i:source.index(end, i)]


def native():
    gl = section("deadlib-render/src/opengl/cgl.m", "void deadlib_cgl_swap", "void deadlib_cgl_destroy")
    layer = section("deadlib-render-backend-software/src/surface/macos.m",
                    "static inline void publish", "int deadlib_layer_present")
    dialog = section("deadlib-platform/src/appkit.m", "typedef struct", "bool deadlib_set_app_icon")
    # Use the same opaque panel operation on each side, including the pool.
    i = dialog.index("        NSOpenPanel")
    dialog = dialog[:i] + "        return panel(title, length);\n" + dialog[dialog.index("\n    }\n}", i):]
    body = gl + layer.replace("static inline void publish", "void new_publish") + dialog
    (OUT / "native.m").write_text(body)
    subprocess.run(["clang", "-target", "x86_64-apple-macos10.13", "-O3", "-fomit-frame-pointer",
                    "-fobjc-arc", "-include", str(HERE / "wrappers.h"), "-S",
                    "native.m", "-o", "native.s"], cwd=OUT, check=True)


def function(asm, symbol):
    body = asm.split("\n" + symbol + ":", 1)[1].split(".cfi_endproc", 1)[0]
    lines = [line.split("##")[0].rstrip() for line in body.splitlines()]
    return "\n.p2align 4\n.globl " + symbol + "\n" + symbol + ":\n" + "\n".join(
        line for line in lines if line and ".cfi_" not in line) + "\n"


def isolate(asm, symbols, stem):
    # The x86_64 SysV scalar/pointer ABI matches these Darwin functions.
    # Preserve instructions, seed warm selector caches and trap cold paths.
    text = ".text\n" + "".join(function(asm, symbol) for symbol in symbols)
    refs = set(re.findall(r"([.\w$]+)\(%rip\)", text)) - set(symbols)
    text += ".data\n.p2align 3\n"
    for ref in sorted(refs - {"GOTPCREL"}):
        text += f"{ref}: .quad 1\n"
    text += ".text\n"
    for cold in sorted(set(re.findall(r"(?:callq|jmp)\s+(__R\w+|_sel_registerName)", text))):
        text += f"{cold}: ud2\n"
    if stem == "before":
        # The timing build calls libc directly, without any allocation probe.
        plain = text.replace("_malloc", "malloc").replace("_free", "free")
        (OUT / "timed.s").write_text(plain + '.section .note.GNU-stack,"",@progbits\n')
        subprocess.run(["clang", "-c", "timed.s", "-o", "timed.o"], cwd=OUT, check=True)
    path = OUT / (stem + ".s")
    path.write_text(text + '.section .note.GNU-stack,"",@progbits\n')
    subprocess.run(["clang", "-c", str(path), "-o", str(OUT / (stem + ".o"))], check=True)


def build():
    native()
    files = (OUT / "target").rglob("appkit_reference-*.s")
    old = max(files, key=lambda p: p.stat().st_mtime).read_text()
    callback = re.search(r"leaq\s+(_+R\w+function_wrapper\w+)\(%rip\)", function(old, "_old_panel"))[1]
    isolate(old, ["_old_swap", "_old_update", "_old_interval", "_old_publish",
                  "_old_panel", callback], "before")
    isolate((OUT / "native.s").read_text(),
            ["_deadlib_cgl_swap", "_deadlib_cgl_update", "_deadlib_cgl_interval",
             "_new_publish", "_deadlib_pick_folder", "_openFolder"], "after")
    # Import system calls through the dynamic linker as on macOS. Static
    # linking would convert only the old direct calls into local branches.
    subprocess.run(["clang", "-O3", "-shared", "-fPIC", str(HERE / "system.c"),
                    "-o", "libstandin.so"], cwd=OUT, check=True)
    for mode in ("cycles", "allocations"):
        before = "timed.o" if mode == "cycles" else "before.o"
        subprocess.run(["rustc", "--edition=2024", "-O", "-C", "panic=abort",
                        "--cfg", f'feature="{mode}"', "-C", f"link-arg={before}",
                        "-C", "link-arg=after.o", "-C", "link-arg=-L.", "-C", "link-arg=-lstandin",
                        "-C", "link-arg=-Wl,-rpath,$ORIGIN", str(HERE / "measure.rs"), "-o", mode],
                       cwd=OUT, check=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference", action="store_true")
    if parser.parse_args().reference:
        reference()
    else:
        build()
