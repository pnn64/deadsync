#[path = "../../build_support/appkit.rs"]
mod appkit;

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=src/backend/desktop/native.h");
        appkit::compile(
            "deadlib_window",
            "src/backend/desktop/appkit.m",
            &[
                "AppKit",
                "CoreGraphics",
                "QuartzCore",
                "CoreVideo",
                "Foundation",
            ],
        );
    }
}
