# Vulkan shader development

The Vulkan backend embeds SPIR-V files from
`crates/deadlib-render-backend-vulkan/src/shaders/spirv/`. Normal game builds
do not invoke any shader compiler. The original GLSL files in
`crates/deadlib-render-backend-vulkan/src/shaders/` remain the source of truth.

This tool has its own Cargo workspace and lockfile, explicitly excluded
from the game workspace. It uses shaderc and shaderc-sys 0.10.1 with the
bundled compiler sources, even when a system shaderc is installed. Only
shader developers and the shader CI job need the native compiler toolchain.

## Regeneration

Install Rust, a C/C++ toolchain, CMake, Ninja, Python 3 and SPIRV-Tools
(`spirv-val` must be on PATH). On Windows the Vulkan SDK includes the
validator; on Debian/Ubuntu the prerequisites are available with:

```sh
sudo apt-get install build-essential cmake ninja-build python3 spirv-tools
```

From the repository root:

```sh
cargo run --locked --manifest-path tools/vulkan-shaders/Cargo.toml -- --write
cargo run --locked --manifest-path tools/vulkan-shaders/Cargo.toml -- --check
cargo test --locked --manifest-path tools/vulkan-shaders/Cargo.toml
```

Commit changed GLSL and regenerated binaries together. Both commands compile
and validate every supported Vulkan shader, using GLSL, Vulkan 1.0, SPIR-V 1.0
and entry point `main`. They preserve the old compiler settings: performance
optimization for release, zero optimization plus debug information for debug.
The source name uses forward slashes and source text uses LF endings. The
binary is written explicitly in little-endian word order. The tiny renderer
build script only selects the variant using Cargo's original PROFILE rule.

`--write` replaces only changed binaries after validation; `--check` compares
fresh compiler output byte for byte without writing anything. Missing, stale
or orphaned generated modules cause a nonzero exit. The separate
`vulkan-shaders` GitHub Actions workflow runs the check on shader/backend
and tool changes and verifies that the game dependency graph excludes the
shader compiler. The loader/driver dependencies required to run Vulkan
remain in place.

## Paced Vulkan shaders

The paced renderer embeds eight SPIR-V 1.3 modules under
`crates/deadlib-render-backend-vulkan/src/paced/spirv/`. Their four WGSL
sources live beside them in `paced/shaders/`; they are preserved verbatim
from the proven native implementation. The separate tool provides a pinned
Naga 31.0.1 developer-only writer to reproduce these exact modules, with no
WGPU crate or runtime shader compiler in the game.

```sh
cargo run --locked --manifest-path tools/vulkan-shaders/Cargo.toml --no-default-features --features paced-wgsl --bin paced -- --check
cargo run --locked --manifest-path tools/vulkan-shaders/Cargo.toml --no-default-features --features paced-wgsl --bin paced -- --write
```

Validate the resulting modules with `spirv-val --target-env vulkan1.1`.
Keep the source, writer settings and generated SPIR-V together.

## Migration evidence

The seven release modules are byte-identical to fresh output from the
previous Windows MSVC build script. The seven debug disassemblies are
identical after normalizing the original source-path separator. All 14
modules pass `spirv-val --target-env vulkan1.0`.
Fresh generation on both Windows MSVC and Debian Linux produces the
same bytes for all 14 modules. The tool's freshness test exercises
missing, stale, corrupted and orphaned binaries, LF/CRLF normalization,
and preservation of generated files when shader compilation fails.

The root Cargo lockfile no longer includes shaderc, shaderc-sys, cmake,
link-cplusplus or roxmltree. The generated debug and release modules
occupy 52,476 bytes in total.

Measured on 2026-12-03, Windows x86-64 MSVC, Intel Xeon E5-2696 v4,
Rust 1.100.0, default development profile, separate empty target directories
with registry dependencies already downloaded:

| Vulkan backend clean build | Wall time |
|---|---:|
| Original build-time compiler | 84.45 s |
| Checked-in SPIR-V | 22.59 s |

This is a 61.86 s (73.25%) reduction for the backend and its dependency
closure, measured once per version. It is not a measurement of the entire
game's clean build or runtime performance.

Reproduce the timing on each revision using a distinct empty target directory:

```sh
cargo build --locked -p deadlib-render-backend-vulkan --target-dir target/shader-audit/cold-build --timings
```

Only the separate regeneration tool builds the native shader compiler.
