//! Build the Unix framebuffer bindings with the target's system headers.
use std::{env, path::PathBuf, process::Command};

#[path = "../../build_support/appkit.rs"]
mod appkit;

fn main() {
    let os = env::var("CARGO_CFG_TARGET_OS").unwrap();
    if os == "macos" {
        appkit::compile(
            "deadlib_layer",
            "src/surface/macos.m",
            &["AppKit", "Foundation", "CoreGraphics", "QuartzCore"],
        );
        return;
    }
    if env::var_os("CARGO_CFG_UNIX").is_none() {
        return;
    }
    let target = env::var("TARGET").unwrap();
    let key = target.replace('-', "_");
    let linker = format!("CARGO_TARGET_{}_LINKER", key.to_uppercase());
    let cc_key = format!("CC_{key}");
    let ar_key = format!("AR_{key}");
    for var in ["CC", "AR", &cc_key, &ar_key, &linker] {
        println!("cargo:rerun-if-env-changed={var}");
    }
    let cc = env::var(&cc_key).or_else(|_| env::var(linker));
    if env::var("HOST").unwrap() != target && cc.is_err() {
        println!("cargo:warning=Set {cc_key} to compile native framebuffer bindings for {target}");
        return;
    }
    let cc = cc
        .or_else(|_| env::var("CC"))
        .unwrap_or_else(|_| "cc".into());
    let ar = env::var(ar_key)
        .or_else(|_| env::var("AR"))
        .unwrap_or_else(|_| "ar".into());
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut archive = Command::new(ar);
    archive
        .arg("crs")
        .arg(output.join("libdeadlib_framebuffer.a"));
    for file in ["storage", "x11", "wayland"] {
        let path = format!("src/surface/unix/{file}.c");
        println!("cargo:rerun-if-changed={path}");
        let obj = output.join(format!("{file}.o"));
        let mut cmd = Command::new(&cc);
        cmd.args([
            "-std=gnu11",
            "-O3",
            "-fPIC",
            "-Wall",
            "-Wextra",
            "-Werror=implicit-function-declaration",
            "-c",
            &path,
            "-o",
        ])
        .arg(&obj);
        if os == "freebsd" {
            cmd.arg("-I/usr/local/include");
        }
        assert!(
            cmd.status().expect("native framebuffer compiler").success(),
            "failed to compile {file}"
        );
        archive.arg(obj);
    }
    assert!(
        archive
            .status()
            .expect("archive framebuffer bindings")
            .success()
    );
    println!("cargo:rustc-link-search=native={}", output.display());
}
