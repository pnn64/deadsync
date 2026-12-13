#[path = "../../build_support/appkit.rs"]
mod appkit;

fn main() {
    appkit::compile("deadlib_appkit", "src/appkit.m", &["AppKit", "Foundation"]);
}
