// Offline generator; the application only embeds the resulting SPIR-V.
fn main() {
    use naga::{ShaderStage, back::spv, proc, valid};
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/deadlib-render-backend-vulkan/src/paced/spirv");
    let write = match std::env::args().nth(1).as_deref() {
        Some("--write") => true,
        Some("--check") => false,
        _ => panic!("usage: paced --write|--check"),
    };
    let options = spv::Options {
        // Vulkan 1.1 is the paced backend's minimum; no optional shader
        // capabilities are required by these four shaders.
        lang_version: (1, 3),
        flags: spv::WriterFlags::LABEL_VARYINGS | spv::WriterFlags::FORCE_POINT_SIZE,
        bounds_check_policies: proc::BoundsCheckPolicies {
            index: proc::BoundsCheckPolicy::Restrict,
            buffer: proc::BoundsCheckPolicy::Restrict,
            image_load: proc::BoundsCheckPolicy::Restrict,
            binding_array: proc::BoundsCheckPolicy::Unchecked,
        },
        ..Default::default()
    };
    for (name, source) in [
        (
            "sprite",
            include_str!(
                "../../../../crates/deadlib-render-backend-vulkan/src/paced/shaders/sprite.wgsl"
            ),
        ),
        (
            "yuv",
            include_str!(
                "../../../../crates/deadlib-render-backend-vulkan/src/paced/shaders/yuv.wgsl"
            ),
        ),
        (
            "mesh",
            include_str!(
                "../../../../crates/deadlib-render-backend-vulkan/src/paced/shaders/mesh.wgsl"
            ),
        ),
        (
            "tmesh",
            include_str!(
                "../../../../crates/deadlib-render-backend-vulkan/src/paced/shaders/tmesh.wgsl"
            ),
        ),
    ] {
        let module = naga::front::wgsl::parse_str(source).unwrap();
        let info = valid::Validator::new(valid::ValidationFlags::all(), valid::Capabilities::all())
            .validate(&module)
            .unwrap();
        for (stage, entry, suffix) in [
            (ShaderStage::Vertex, "vs_main", "vert"),
            (ShaderStage::Fragment, "fs_main", "frag"),
        ] {
            let words = spv::write_vec(
                &module,
                &info,
                &options,
                Some(&spv::PipelineOptions {
                    shader_stage: stage,
                    entry_point: entry.into(),
                }),
            )
            .unwrap();
            let bytes: Vec<_> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
            let path = root.join(format!("{name}.{suffix}.spv"));
            if write {
                std::fs::write(&path, &bytes).unwrap();
            } else {
                assert_eq!(
                    std::fs::read(&path).unwrap(),
                    bytes,
                    "stale shader: {}",
                    path.display()
                );
            }
            println!("{}: {} bytes", path.display(), bytes.len());
        }
    }
}
