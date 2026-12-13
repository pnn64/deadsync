//! Compile only the target's native window bindings with its system compiler.
use std::{env, path::PathBuf, process::Command};

fn main() {
    let os = env::var("CARGO_CFG_TARGET_OS").unwrap();
    if os == "windows" {
        return;
    }
    let host = env::var("HOST").unwrap();
    let target = env::var("TARGET").unwrap();
    let key = target.replace('-', "_");
    let apple = os == "macos";
    let cross = env::var(format!("CC_{key}"))
        .or_else(|_| env::var(format!("CARGO_TARGET_{}_LINKER", key.to_uppercase())));
    // A cross-platform cargo check without a target SDK can still check Rust.
    if host != target && cross.is_err() && !(apple && host.contains("apple")) {
        println!("cargo:warning=Set CC_{key} to compile the native window bindings for {target}");
        return;
    }
    let cc = cross
        .or_else(|_| env::var("CC"))
        .unwrap_or_else(|_| "cc".into());
    let ar = env::var(format!("AR_{key}"))
        .or_else(|_| env::var("AR"))
        .unwrap_or_else(|_| "ar".into());
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let dir = "src/backend/desktop";
    for key in ["CC", "AR", &format!("CC_{key}"), &format!("AR_{key}")] {
        println!("cargo:rerun-if-env-changed={key}");
    }
    println!("cargo:rerun-if-changed={dir}/native.h");
    println!("cargo:rerun-if-changed={dir}/key_text.h");
    println!("cargo:rerun-if-changed={dir}/wayland_frame.h");
    let files: &[&str] = if apple {
        &["appkit.m"]
    } else {
        &["x11.c", "wayland.c"]
    };
    let mut archive = Command::new(ar);
    archive.arg("crs").arg(out.join("libdeadlib_window.a"));
    for file in files {
        let path = format!("{dir}/{file}");
        println!("cargo:rerun-if-changed={path}");
        let obj = out.join(format!("{file}.o"));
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
        if apple {
            cmd.args([
                "-fobjc-arc",
                "-fblocks",
                "-arch",
                if target.starts_with("aarch64") {
                    "arm64"
                } else {
                    "x86_64"
                },
            ]);
        } else if os == "freebsd" {
            cmd.arg("-I/usr/local/include");
        }
        assert!(
            cmd.status().expect("native window compiler").success(),
            "failed to compile {file}"
        );
        archive.arg(obj);
    }
    assert!(
        archive
            .status()
            .expect("archive native window objects")
            .success()
    );
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=deadlib_window");
    if apple {
        println!("cargo:rustc-link-lib=objc");
        for framework in [
            "AppKit",
            "CoreGraphics",
            "QuartzCore",
            "CoreVideo",
            "Foundation",
        ] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
    } else if os == "linux" {
        println!("cargo:rustc-link-lib=dl");
    }
}
