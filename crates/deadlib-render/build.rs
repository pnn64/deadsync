#[path = "../../build_support/appkit.rs"]
mod appkit;

fn main() {
    appkit::compile("deadlib_cgl", "src/opengl/cgl.m", &["AppKit", "Foundation"]);
}
