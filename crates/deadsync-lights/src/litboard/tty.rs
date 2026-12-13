//! Litboard's native termios ABI. Keep the system's raw-mode and baud-rate
//! helpers so each driver gets the same control characters and speed encoding.
use std::ffi::c_int;

// Both tcflag_t and speed_t use unsigned long on Darwin, unsigned int elsewhere.
#[cfg(target_os = "macos")]
pub type Word = std::ffi::c_ulong;
#[cfg(not(target_os = "macos"))]
pub type Word = std::ffi::c_uint;

pub const NCCS: usize = if cfg!(not(target_os = "linux")) {
    20
} else if cfg!(any(target_arch = "sparc", target_arch = "sparc64")) {
    17
} else if cfg!(all(
    target_env = "musl",
    any(target_arch = "powerpc", target_arch = "powerpc64")
)) {
    19
} else {
    32
};

const SPEED_FIELDS: usize = if cfg!(all(
    target_env = "gnu",
    any(
        target_arch = "mips",
        target_arch = "mips64",
        target_arch = "mips32r6",
        target_arch = "mips64r6",
        target_arch = "sparc",
        target_arch = "sparc64"
    )
)) {
    0
} else {
    2
};

#[repr(C)]
pub struct Termios {
    pub c_iflag: Word,
    pub c_oflag: Word,
    pub c_cflag: Word,
    pub c_lflag: Word,
    #[cfg(target_os = "linux")]
    pub c_line: u8,
    pub c_cc: [u8; NCCS],
    // System helpers own both speed fields. On the older MIPS and SPARC
    // glibc ABI, the rates live entirely in c_cflag.
    pub speeds: [Word; SPEED_FIELDS],
}

// PowerPC Linux uses the BSD control flag positions but its own baud code.
const POWERPC: bool = cfg!(any(target_arch = "powerpc", target_arch = "powerpc64"));
const BSD_FLAGS: bool = cfg!(not(target_os = "linux")) || POWERPC;
pub const CSIZE: Word = if BSD_FLAGS { 0x300 } else { 0x30 };
pub const CS8: Word = CSIZE;
pub const CSTOPB: Word = if BSD_FLAGS { 0x400 } else { 0x40 };
pub const CREAD: Word = if BSD_FLAGS { 0x800 } else { 0x80 };
pub const PARENB: Word = if BSD_FLAGS { 0x1000 } else { 0x100 };
pub const CLOCAL: Word = if BSD_FLAGS { 0x8000 } else { 0x800 };
pub const B115200: Word = if cfg!(not(target_os = "linux")) {
    115_200
} else if POWERPC {
    0o21
} else {
    0x1002
};

pub const TCSANOW: c_int = if cfg!(all(
    target_os = "linux",
    not(target_env = "musl"),
    any(
        target_arch = "mips",
        target_arch = "mips64",
        target_arch = "mips32r6",
        target_arch = "mips64r6"
    )
)) {
    0x540e
} else {
    0
};

// Keep the glibc ABI used by the original baud setters. Both functions
// take an encoded speed, and their symbol versions vary by architecture.
macro_rules! speed_setters {
    ($($version:literal => $platform:meta),+ $(,)?) => {
        unsafe extern "C" {
            $(#[cfg_attr(all(target_env = "gnu", $platform),
                link_name = concat!("cfsetispeed@GLIBC_", $version))])*
            pub fn cfsetispeed(settings: *mut Termios, speed: Word) -> c_int;
            $(#[cfg_attr(all(target_env = "gnu", $platform),
                link_name = concat!("cfsetospeed@GLIBC_", $version))])*
            pub fn cfsetospeed(settings: *mut Termios, speed: Word) -> c_int;
        }
    };
}

speed_setters! {
    "2.2.5" => all(target_arch = "x86_64", target_pointer_width = "64"),
    "2.16" => all(target_arch = "x86_64", target_pointer_width = "32"),
    "2.17" => target_arch = "aarch64",
    "2.4" => target_arch = "arm",
    "2.0" => any(
        target_arch = "x86", target_arch = "m68k", target_arch = "sparc",
        target_arch = "powerpc", target_arch = "mips", target_arch = "mips32r6",
        target_arch = "mips64", target_arch = "mips64r6"
    ),
    "2.17" => all(target_arch = "powerpc64", target_endian = "little"),
    "2.3" => all(target_arch = "powerpc64", target_endian = "big"),
    "2.2" => any(target_arch = "sparc64", target_arch = "s390x"),
    "2.27" => target_arch = "riscv64",
    "2.33" => target_arch = "riscv32",
    "2.29" => target_arch = "csky",
    "2.36" => target_arch = "loongarch64",
}

unsafe extern "C" {
    pub fn cfmakeraw(settings: *mut Termios);
    #[cfg_attr(
        all(
            target_env = "gnu",
            any(
                target_arch = "mips",
                target_arch = "mips32r6",
                target_arch = "mips64",
                target_arch = "mips64r6",
                target_arch = "sparc"
            )
        ),
        link_name = "tcgetattr@GLIBC_2.0"
    )]
    #[cfg_attr(
        all(target_env = "gnu", target_arch = "sparc64"),
        link_name = "tcgetattr@GLIBC_2.2"
    )]
    pub fn tcgetattr(fd: c_int, settings: *mut Termios) -> c_int;
    #[cfg_attr(
        all(
            target_env = "gnu",
            any(
                target_arch = "mips",
                target_arch = "mips32r6",
                target_arch = "mips64",
                target_arch = "mips64r6",
                target_arch = "sparc"
            )
        ),
        link_name = "tcsetattr@GLIBC_2.0"
    )]
    #[cfg_attr(
        all(target_env = "gnu", target_arch = "sparc64"),
        link_name = "tcsetattr@GLIBC_2.2"
    )]
    pub fn tcsetattr(fd: c_int, action: c_int, settings: *const Termios) -> c_int;
}
