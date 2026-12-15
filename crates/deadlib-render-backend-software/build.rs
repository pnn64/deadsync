#[path = "../../build_support/appkit.rs"]
mod appkit;

fn main() {
    appkit::compile(
        "deadlib_layer",
        "src/surface/macos.m",
        &["AppKit", "Foundation", "CoreGraphics", "QuartzCore"],
    );
}
