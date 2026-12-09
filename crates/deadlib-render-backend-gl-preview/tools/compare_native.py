"""Build the optional Windows A/B host outside the dependency-free crate."""
import pathlib, shutil, subprocess, os, sys
root=pathlib.Path(__file__).resolve().parents[3]
scene='scene' in sys.argv[1:]; facade='facade' in sys.argv[1:]; scene=scene or facade; name='gl-preview-facade-ab' if facade else ('gl-preview-scene-ab' if scene else 'gl-preview-ab')
location=root/'target'/name;location.mkdir(parents=True,exist_ok=True)
crates=root/'crates';tool=pathlib.Path(__file__).with_name('compare_scene.rs' if scene else 'compare_native.rs').as_posix()
deps=['deadlib-render-backend-gl','deadlib-render-backend-gl-preview','deadlib-render-core','deadlib-window','deadlib-image']
manifest=f'''[workspace]
[package]
name = "{name}"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "{name}"
path = "{tool}"
[features]
preview = []
facade = ["preview", "dep:deadlib-render"]
[profile.release]
opt-level = 3
overflow-checks = false
debug-assertions = false
lto = true
debug = false
panic = "abort"
[dependencies]
'''+ '\n'.join(f'{d} = {{ path = "{(crates/d).as_posix()}" }}' for d in deps)
manifest += '\ndeadlib-render = { path = \"'+(crates/'deadlib-render').as_posix()+'\", optional = true }\n'
(location/'Cargo.toml').write_text(manifest,encoding='utf-8')
if not (location/'Cargo.lock').exists(): shutil.copyfile(root/'Cargo.lock',location/'Cargo.lock')
env=os.environ.copy();env['CARGO_TARGET_DIR']=str(root/'target')
features=[] if 'baseline' in sys.argv[1:] else ['--features','facade' if facade else 'preview']
subprocess.run(['cargo','build','--offline','--release','--manifest-path',str(location/'Cargo.toml'),*features],env=env,check=True)
