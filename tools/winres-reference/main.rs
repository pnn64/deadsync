//! Windows build-host differential probe. Run via check.py.
#[path = "../../build_support/windows_resource.rs"]
mod native;

#[cfg(feature = "allocations")]
#[path = "../serial-reference/allocations.rs"]
mod measure;
#[cfg(not(feature = "allocations"))]
#[path = "../serial-reference/cycles.rs"]
mod measure;

use std::{env, error::Error, fs, path::PathBuf};
use winres::WindowsResource;

const ICON: &str = "assets/graphics/icon/icon.ico";

fn old() -> Result<(), Box<dyn Error>> {
    println!("cargo:rerun-if-changed={ICON}");
    if fs::metadata(ICON).is_err() {
        return Err(format!("missing Windows icon file: {ICON}").into());
    }
    WindowsResource::new().set_icon(ICON).compile()?;
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    match env::args().nth(1).as_deref() {
        Some("old") => return old(),
        Some("new") => return native::embed(),
        _ => {}
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let script = out.join("resource.rc");
    measure::compare(
        "prepare",
        1,
        || {
            WindowsResource::new()
                .set_icon(ICON)
                .write_resource_file(&script)
                .unwrap()
        },
        || {
            std::hint::black_box(native::prepare(&out).unwrap());
        },
    );
    measure::compare("embed", 1, || old().unwrap(), || native::embed().unwrap());
    Ok(())
}
