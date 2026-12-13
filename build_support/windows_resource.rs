//! Windows build-host support. Keep the SDK/compiler choice independent of
//! the target architecture (including the Windows 7 target).
use std::{
    env,
    error::Error,
    ffi::{OsStr, OsString},
    fs, io,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    process::Command,
};

const ICON: &str = "assets/graphics/icon/icon.ico";

pub fn embed() -> Result<(), Box<dyn Error>> {
    println!("cargo:rerun-if-changed={ICON}");
    if fs::metadata(ICON).is_err() {
        return Err(format!("missing Windows icon file: {ICON}").into());
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    prepare(&out)?.compile(&out)
}

pub(crate) struct Resources {
    toolkit: PathBuf,
    script: PathBuf,
}

pub(crate) fn prepare(out: &Path) -> io::Result<Resources> {
    let toolkit = if cfg!(target_env = "msvc") {
        sdk_directory().unwrap_or_default()
    } else {
        PathBuf::from(r"\")
    };
    let script = out.join("resource.rc");
    fs::write(&script, resource_script())?;
    Ok(Resources { toolkit, script })
}

fn resource_script() -> String {
    // Match the four packed version words, including the zero revision.
    // The string fields keep Cargo's full version (including prereleases).
    let packed = (env!("CARGO_PKG_VERSION_MAJOR").parse::<u64>().unwrap_or(0) << 48)
        | (env!("CARGO_PKG_VERSION_MINOR").parse::<u64>().unwrap_or(0) << 32)
        | (env!("CARGO_PKG_VERSION_PATCH").parse::<u64>().unwrap_or(0) << 16);
    let major = (packed >> 48) as u16;
    let minor = (packed >> 32) as u16;
    let patch = (packed >> 16) as u16;
    let name = env!("CARGO_PKG_NAME");
    let version = env!("CARGO_PKG_VERSION");
    format!(
        r#"#pragma code_page(65001)
1 VERSIONINFO
FILEVERSION {major}, {minor}, {patch}, 0
PRODUCTVERSION {major}, {minor}, {patch}, 0
FILEFLAGSMASK 0x3f
FILEFLAGS 0x0
FILEOS 0x40004
FILETYPE 0x1
FILESUBTYPE 0x0
{{
BLOCK "StringFileInfo"
{{
BLOCK "000004b0"
{{
VALUE "ProductName", "{name}"
VALUE "FileDescription", "{name}"
VALUE "ProductVersion", "{version}"
VALUE "FileVersion", "{version}"
}}
}}
BLOCK "VarFileInfo" {{
VALUE "Translation", 0x0, 0x04b0
}}
}}
1 ICON "{ICON}"

"#
    )
}

fn option(prefix: &str, path: &OsStr) -> OsString {
    let mut arg = OsString::with_capacity(prefix.len() + path.len());
    arg.push(prefix);
    arg.push(path);
    arg
}

impl Resources {
    pub(crate) fn compile(self, out: &Path) -> Result<(), Box<dyn Error>> {
        let manifest = env::var_os("CARGO_MANIFEST_DIR").unwrap();
        let kind = match env::var("CARGO_CFG_TARGET_ENV")?.as_str() {
            "msvc" => {
                let mut rc = self.toolkit.join("rc.exe");
                if !rc.exists() {
                    rc = self.toolkit.join("bin").join(RC);
                }
                println!("Selected RC path: '{}'", rc.display());
                let output = Command::new(rc)
                    .arg(option("/I", &manifest))
                    .arg(option("/fo", out.join("resource.lib").as_os_str()))
                    .arg(self.script)
                    .output()?;
                println!(
                    "RC Output:\n{}\n------",
                    String::from_utf8_lossy(&output.stdout)
                );
                println!(
                    "RC Error:\n{}\n------",
                    String::from_utf8_lossy(&output.stderr)
                );
                if !output.status.success() {
                    return Err(io::Error::other("Could not compile resource file").into());
                }
                "dylib"
            }
            "gnu" => {
                let object = out.join("resource.o");
                let status = Command::new("windres.exe")
                    .current_dir(&self.toolkit)
                    .arg(option("-I", &manifest))
                    .arg(self.script)
                    .arg(&object)
                    .status()?;
                if !status.success() {
                    return Err(io::Error::other("Could not compile resource file").into());
                }
                let status = Command::new("ar.exe")
                    .current_dir(self.toolkit)
                    .arg("rsc")
                    .arg(out.join("libresource.a"))
                    .arg(object)
                    .status()?;
                if !status.success() {
                    return Err(io::Error::other(
                        "Could not create static library for resource file",
                    )
                    .into());
                }
                "static"
            }
            _ => {
                return Err(io::Error::other(
                    "Can only compile resource file when target_env is \"gnu\" or \"msvc\"",
                )
                .into());
            }
        };
        println!("cargo:rustc-link-search=native={}", out.display());
        println!("cargo:rustc-link-lib={kind}=resource");
        Ok(())
    }
}

const RC: &str = if cfg!(target_arch = "x86_64") {
    r"x64\rc.exe"
} else {
    r"x86\rc.exe"
};

// Preserve the old discovery order: first matching root in the 32-bit
// registry view, last matching bin subdirectory, then the unversioned bin.
fn compiler_directory(root: &Path) -> Option<PathBuf> {
    let bin = root.join("bin");
    let mut selected = None;
    if let Ok(entries) = bin.read_dir() {
        for entry in entries.flatten() {
            let path = entry.path().join(RC);
            if path.exists() {
                selected = Some(path);
            }
        }
    }
    let mut compiler = selected.or_else(|| {
        let path = bin.join(RC);
        path.exists().then_some(path)
    })?;
    compiler.pop();
    Some(compiler)
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegOpenKeyExW(
        root: isize,
        path: *const u16,
        options: u32,
        access: u32,
        key: *mut isize,
    ) -> i32;
    fn RegEnumValueW(
        key: isize,
        index: u32,
        name: *mut u16,
        len: *mut u32,
        reserved: *mut u32,
        kind: *mut u32,
        data: *mut u8,
        size: *mut u32,
    ) -> i32;
    fn RegCloseKey(key: isize) -> i32;
}

struct Key(isize);
impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: this handle came from a successful RegOpenKeyExW.
        unsafe {
            RegCloseKey(self.0);
        }
    }
}

fn sdk_directory() -> Option<PathBuf> {
    const HKLM: isize = 0x80000002u32 as i32 as isize;
    const KEY_QUERY_VALUE: u32 = 1;
    const KEY_WOW64_32KEY: u32 = 0x200;
    const REG_SZ: u32 = 1;
    const ERROR_MORE_DATA: i32 = 234;
    let path = b"SOFTWARE\\Microsoft\\Windows Kits\\Installed Roots\0".map(u16::from);
    let mut key = 0;
    // SAFETY: path is terminated and the output is a writable handle slot.
    if unsafe {
        RegOpenKeyExW(
            HKLM,
            path.as_ptr(),
            0,
            KEY_QUERY_VALUE | KEY_WOW64_32KEY,
            &mut key,
        )
    } != 0
    {
        return None;
    }
    let key = Key(key);
    let mut name = [0u16; 16384];
    let mut value = [0u16; 32768];
    let prefix = b"KitsRoot".map(u16::from);
    for index in 0.. {
        let mut len = name.len() as u32;
        let mut size = size_of_val(&value) as u32;
        let mut kind = 0;
        // SAFETY: name capacity is in UTF-16 units, value capacity in bytes.
        let status = unsafe {
            RegEnumValueW(
                key.0,
                index,
                name.as_mut_ptr(),
                &mut len,
                std::ptr::null_mut(),
                &mut kind,
                value.as_mut_ptr().cast(),
                &mut size,
            )
        };
        match status {
            ERROR_MORE_DATA => continue,
            0 => {}
            _ => return None,
        }
        if kind == REG_SZ && name[..len as usize].starts_with(&prefix) {
            let units = &value[..size as usize / 2];
            let root = OsString::from_wide(units.strip_suffix(&[0]).unwrap_or(units));
            if let Some(dir) = compiler_directory(Path::new(&root)) {
                return Some(dir);
            }
        }
    }
    None
}
