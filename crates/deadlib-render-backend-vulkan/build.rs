fn main() {
    // Preserve the original Cargo PROFILE selection (also for custom profiles).
    // Shader generation itself is exclusively a developer-tool/CI operation.
    let profile = match std::env::var("PROFILE").as_deref() {
        Ok("release") => "release",
        _ => "debug",
    };
    println!("cargo:rustc-env=DEADLIB_VULKAN_SHADER_PROFILE={profile}");
    println!("cargo:rerun-if-changed=build.rs");
}
