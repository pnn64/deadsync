"""Build a common optimized comparison host OUTSIDE the dependency-free crate."""
import os, pathlib, shutil, subprocess, hashlib, sys
root = pathlib.Path(__file__).resolve().parents[3]
facade = "facade" in sys.argv[1:]
scene = facade or "scene" in sys.argv[1:]
name = "directx-facade-ab" if facade else "directx-scene-ab" if scene else "directx-preview-ab"
location = root / "target" / name
location.mkdir(parents=True, exist_ok=True)
crates = root / "crates"
source = pathlib.Path(__file__).with_name("compare_scene.rs" if scene else "compare_native.rs").as_posix()
deps = ["deadlib-render-backend-directx-preview", "deadlib-render-backend-gl-preview",
        "deadlib-render-backend-gl", "deadlib-render-core", "deadlib-window", "deadlib-image"]
if scene: deps.remove("deadlib-render-backend-gl-preview")
manifest = f"""[workspace]
[package]
name = "{name}"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "{name}"
path = "{source}"
[features]
preview = []
facade = ["preview", "dep:deadlib-render"]
[profile.release]
opt-level = 3
lto = true
overflow-checks = false
debug-assertions = false
debug = false
panic = "abort"
[dependencies]
""" + "\n".join(f'{d} = {{ path = "{(crates/d).as_posix()}" }}' for d in deps) + "\n"
manifest += f'deadlib-render = {{ path = "{(crates/"deadlib-render").as_posix()}", optional = true }}\n'
(location / "Cargo.toml").write_text(manifest, encoding="utf-8")
if not (location / "Cargo.lock").exists():
    shutil.copyfile(root / "Cargo.lock", location / "Cargo.lock")
env = os.environ.copy()
env["CARGO_TARGET_DIR"] = str(root / "target")
subprocess.run(["cargo", "build", "--release", "--offline", "--manifest-path", str(location / "Cargo.toml"), *(["--features","facade" if facade else "preview"] if scene else [])], check=True, env=env)
exe = location / (name+".exe")
shutil.copy2(root / "target/release" / (name+".exe"), exe)
print(exe, hashlib.sha256(exe.read_bytes()).hexdigest())
