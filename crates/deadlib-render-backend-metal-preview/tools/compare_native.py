"""Build the actual native/preview A/B host outside the zero-dependency crate.

Usage on macOS:
    python3 tools/compare_native.py baseline
    python3 tools/compare_native.py
    python3 tools/compare_native.py scene baseline
    python3 tools/compare_native.py scene
    python3 tools/compare_native.py compare /path/to/native-pixels /path/to/preview-pixels

The saved baseline and candidate executables can be interleaved; both are
built with the same release profile. No dependency enters the preview crate.
"""
import pathlib
import shutil
import subprocess
import sys
import hashlib

root = pathlib.Path(__file__).resolve().parents[3]
tools = pathlib.Path(__file__).resolve().parent
if sys.argv[1:2] == ["compare"]:
    a, b = map(pathlib.Path, sys.argv[2:4])
    paths = sorted(a.glob("*.rgba"))
    assert paths and {p.name for p in paths} == {p.name for p in b.glob("*.rgba")}
    pixels = mismatches = maximum = 0
    for p in paths:
        x, y = p.read_bytes(), (b / p.name).read_bytes()
        assert len(x) == len(y) and len(x) % 4 == 0
        diff = sum(u != v for u, v in zip(x, y))
        delta = max(abs(u - v) for u, v in zip(x, y))
        if diff:
            print(p.name, diff, delta)
        mismatches += diff
        maximum = max(maximum, delta)
        pixels += len(x) // 4
    print(f"frames={len(paths)} pixels={pixels} mismatched_channels={mismatches} max_delta={maximum}")
    sys.exit(bool(mismatches))

if sys.platform != "darwin":
    sys.exit("A/B host requires macOS")
facade = "facade" in sys.argv[1:]
is_scene = "scene" in sys.argv[1:] or facade
name = "metal-facade-ab" if facade else "metal-scene-ab" if is_scene else "metal-preview-ab"
source = "compare_scene.rs" if is_scene else "compare_native.rs"
location = root / "target" / "metal-preview-ab"
location.mkdir(parents=True, exist_ok=True)
deps = [
    "deadlib-render-backend-metal",
    "deadlib-render-core",
    "deadlib-image",
    "deadlib-window",
]
preview = root / "crates" / "deadlib-render-backend-metal-preview"
manifest = f'''[workspace]
[package]
name = "{name}"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "{name}"
path = "{(tools / source).as_posix()}"
[features]
preview = ["dep:deadlib-render-backend-metal-preview"]
scene = ["preview"]
facade = ["scene", "dep:deadlib-render"]
[profile.release]
opt-level = 3
lto = true
overflow-checks = false
debug-assertions = false
debug = false
panic = "abort"
[dependencies]
'''
manifest += "\n".join(
    f'{d} = {{ path = "{(root / "crates" / d).as_posix()}" }}' for d in deps
)
manifest += f'\ndeadlib-render = {{ path = "{(root / "crates" / "deadlib-render").as_posix()}", optional = true }}\n'
manifest += f'\ndeadlib-render-backend-metal-preview = {{ path = "{preview.as_posix()}", optional = true }}\n'
(location / "Cargo.toml").write_text(manifest, encoding="utf-8")
if not (location / "Cargo.lock").exists():
    shutil.copyfile(root / "Cargo.lock", location / "Cargo.lock")
baseline = "baseline" in sys.argv[1:]
options = [] if "--online" in sys.argv else ["--offline"]
features = ["--features", "facade"] if facade else (["--features", "preview" if baseline else "scene"] if is_scene else [] if baseline else ["--features", "preview"])
subprocess.run(
    ["cargo", "build", "--release", *options, "--manifest-path", str(location / "Cargo.toml"),
     "--target-dir", str(location / "target"), *features],
    check=True,
)
exe = location / (("facade-" if facade else "scene-" if is_scene else "") + ("baseline" if baseline else "candidate"))
shutil.copy2(location / "target" / "release" / name, exe)
print(exe, hashlib.sha256(exe.read_bytes()).hexdigest())
