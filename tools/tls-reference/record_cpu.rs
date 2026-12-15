//! Test-only record feature mask. Limit runtime detection, never enable
//! an instruction the processor or OS cannot execute. Keeping the mask
//! immutable lets the same binary exercise each configuration safely.
use std::sync::LazyLock;
pub(super) struct Profile {
    pub name: &'static str,
    pub aes: bool,
    pub clmul: bool,
    pub shuffle: bool,
    pub wide: bool,
}

pub(super) static PROFILE: LazyLock<Profile> = LazyLock::new(|| {
    let name = match std::env::var("DEADSYNC_RECORD_CPU").as_deref() {
        Err(std::env::VarError::NotPresent) => "host",
        Ok("pre-avx") => "pre-avx",
        Ok("no-clmul") => "no-clmul",
        Ok("no-aes") => "no-aes",
        Ok("ssse3") => "ssse3",
        Ok("sse2") => "sse2",
        _ => panic!("invalid record CPU profile"),
    };
    Profile {
        name,
        aes: matches!(name, "host" | "pre-avx" | "no-clmul"),
        clmul: matches!(name, "host" | "pre-avx" | "no-aes"),
        shuffle: name != "sse2",
        wide: name == "host",
    }
});

macro_rules! is_x86_feature_detected {
    ($name:tt) => {
        std::is_x86_feature_detected!($name)
            && match $name {
                "aes" => $crate::cpu::PROFILE.aes,
                "pclmulqdq" => $crate::cpu::PROFILE.clmul,
                "ssse3" => $crate::cpu::PROFILE.shuffle,
                _ => $crate::cpu::PROFILE.wide,
            }
    };
}
