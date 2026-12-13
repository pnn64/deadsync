//! Build one Objective-C translation unit against the target Mac's SDK.
use std::{env, path::PathBuf, process::Command};

pub fn compile(name: &str, source: &str, frameworks: &[&str]) {
    if env::var("CARGO_CFG_TARGET_OS").unwrap() != "macos" {
        return;
    }
    let target = env::var("TARGET").unwrap();
    let key = target.replace('-', "_");
    let linker = format!("CARGO_TARGET_{}_LINKER", key.to_uppercase());
    let cc = format!("CC_{key}");
    let ar = format!("AR_{key}");
    println!("cargo:rerun-if-changed={source}");
    for var in [
        "CC",
        "AR",
        "SDKROOT",
        "MACOSX_DEPLOYMENT_TARGET",
        &cc,
        &ar,
        &linker,
    ] {
        println!("cargo:rerun-if-env-changed={var}");
    }
    let compiler = env::var(&cc).or_else(|_| env::var(linker));
    // As in deadlib-window, allow Rust-only cargo check without a cross SDK.
    if !env::var("HOST").unwrap().ends_with("-apple-darwin") && compiler.is_err() {
        println!("cargo:warning=Set {cc} to compile {source} for {target}");
        return;
    }
    let compiler = compiler
        .or_else(|_| env::var("CC"))
        .unwrap_or_else(|_| "cc".into());
    let ar = env::var(ar)
        .or_else(|_| env::var("AR"))
        .unwrap_or_else(|_| "ar".into());
    let arch = if target.starts_with("aarch64") {
        "arm64"
    } else {
        "x86_64"
    };
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let object = out.join(format!("{name}.o"));
    assert!(
        Command::new(compiler)
            .args([
                "-arch",
                arch,
                "-std=gnu11",
                "-O3",
                "-fomit-frame-pointer",
                "-fobjc-arc",
                "-fblocks",
                "-fPIC",
                "-Wall",
                "-Wextra",
                "-Werror=implicit-function-declaration",
                "-c",
                source,
                "-o"
            ])
            .arg(&object)
            .status()
            .expect("Objective-C compiler")
            .success(),
        "failed to compile {source}"
    );
    assert!(
        Command::new(ar)
            .arg("crs")
            .arg(out.join(format!("lib{name}.a")))
            .arg(object)
            .status()
            .expect("archive AppKit bindings")
            .success()
    );
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static={name}");
    println!("cargo:rustc-link-lib=objc");
    for framework in frameworks {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
}
