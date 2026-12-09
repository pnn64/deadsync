# Vulkan shader regeneration

The single native Vulkan renderer embeds eight SPIR-V 1.3 modules under
`crates/deadlib-render-backend-vulkan/src/paced/spirv/`. The four WGSL
sources are beside them in `paced/shaders/`. They are the same shaders
used by the validated former paced Vulkan renderer.

The separate developer-only workspace pins Naga 31.0.1 and regenerates
these modules; the game has no runtime shader compiler or WGPU dependency.
The old GLSL shaders and shaderc-based tool were removed with the retired
Vulkan implementation.

```sh
cargo run --locked --manifest-path tools/vulkan-shaders/Cargo.toml -- --check
cargo run --locked --manifest-path tools/vulkan-shaders/Cargo.toml -- --write
```

The explicit `--no-default-features --features paced-wgsl --bin paced`
invocation is also retained for existing scripts. Validate regenerated
modules with `spirv-val --target-env vulkan1.1`. Commit shader sources and
the corresponding generated modules together. The CI workflow checks
byte-for-byte regeneration and SPIR-V validation.
