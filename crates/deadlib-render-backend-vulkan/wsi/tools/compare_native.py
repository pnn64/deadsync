"""Build the optional Windows baseline comparison outside the WSI crate."""
import pathlib
import shutil
import subprocess
import os
import sys
def main():
    root = pathlib.Path(__file__).resolve().parents[4]
    location = root / "target" / "vulkan-sprite-ab"
    location.mkdir(parents=True, exist_ok=True)
    crates = root / "crates"
    tool = pathlib.Path(__file__).with_name("compare_native.rs").as_posix()
    dependencies = ["deadlib-render-backend-vulkan",
                    "deadlib-render-core", "deadlib-window", "deadlib-image", "deadlib-os"]
    manifest = f"""[workspace]
[package]
name = "vulkan-sprite-ab"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "vulkan-sprite-ab"
path = "{tool}"
[profile.release]
opt-level = 3
overflow-checks = false
debug-assertions = false
lto = true
debug = false
panic = "abort"
[dependencies]
deadlib-vulkan-wsi = {{ path = "{(crates / "deadlib-render-backend-vulkan" / "wsi").as_posix()}", features = ["standalone"] }}
""" + "\n".join(f'{name} = {{ path = "{(crates / name).as_posix()}" }}' for name in dependencies)
    (location / "Cargo.toml").write_text(manifest, encoding="utf-8")
    if not (location / "Cargo.lock").exists():
        shutil.copyfile(root / "Cargo.lock", location / "Cargo.lock")
    env = os.environ.copy()
    env["CARGO_TARGET_DIR"] = str(root / "target")
    subprocess.run(["cargo", "build", "--offline", "--release", "--manifest-path", str(location / "Cargo.toml")], env=env, check=True)
    if len(sys.argv) > 1:
        subprocess.run([str(root / "target" / "release" / "vulkan-sprite-ab.exe"), *sys.argv[1:]], check=True)
if __name__ == "__main__":
    main()
