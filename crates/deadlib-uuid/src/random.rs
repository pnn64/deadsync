//! OS entropy sources for the desktop targets. The Windows 7 binary must
//! have no ProcessPrng import. Linux supports older glibc and kernel versions.

#[cfg(all(windows, not(target_vendor = "win7")))]
#[inline]
pub(super) fn fill(bytes: &mut [u8; 16]) {
    #[cfg_attr(
        target_arch = "x86",
        link(
            name = "bcryptprimitives",
            kind = "raw-dylib",
            import_name_type = "undecorated"
        )
    )]
    #[cfg_attr(
        not(target_arch = "x86"),
        link(name = "bcryptprimitives", kind = "raw-dylib")
    )]
    unsafe extern "system" {
        fn ProcessPrng(ptr: *mut u8, len: usize) -> i32;
    }
    // SAFETY: the buffer is writable for exactly len bytes.
    if unsafe { ProcessPrng(bytes.as_mut_ptr(), bytes.len()) } != 1 {
        failed()
    }
}

#[cfg(all(windows, target_vendor = "win7"))]
#[inline]
pub(super) fn fill(bytes: &mut [u8; 16]) {
    #[link(name = "advapi32")]
    unsafe extern "system" {
        #[link_name = "SystemFunction036"]
        fn RtlGenRandom(ptr: *mut u8, len: u32) -> u8;
    }
    // SAFETY: length is fixed at 16, which fits ULONG.
    if unsafe { RtlGenRandom(bytes.as_mut_ptr(), 16) } != 1 {
        failed()
    }
}

#[cfg(target_vendor = "apple")]
#[inline]
pub(super) fn fill(bytes: &mut [u8; 16]) {
    unsafe extern "C" {
        fn CCRandomGenerateBytes(ptr: *mut u8, len: usize) -> i32;
    }
    // SAFETY: the system writes at most the supplied buffer size.
    if unsafe { CCRandomGenerateBytes(bytes.as_mut_ptr(), bytes.len()) } != 0 {
        failed()
    }
}

#[cfg(any(windows, target_vendor = "apple"))]
#[cold]
fn failed() -> ! {
    panic!("could not retrieve random bytes for uuid")
}

#[cfg(any(target_os = "freebsd", target_os = "linux"))]
type GetRandom = unsafe extern "C" fn(*mut u8, usize, u32) -> isize;

#[cfg(any(target_os = "freebsd", all(target_os = "linux", target_env = "musl")))]
unsafe extern "C" {
    fn getrandom(ptr: *mut u8, len: usize, flags: u32) -> isize;
}

#[cfg(target_os = "linux")]
fn source() -> Option<GetRandom> {
    #[cfg(not(target_env = "musl"))]
    let read = {
        #[link(name = "dl")]
        unsafe extern "C" {
            fn dlsym(
                handle: *mut std::ffi::c_void,
                name: *const std::ffi::c_char,
            ) -> *mut std::ffi::c_void;
        }
        // SAFETY: RTLD_DEFAULT searches the process-wide libc. The function
        // pointer uses libc's getrandom signature and stays loaded.
        let ptr = unsafe { dlsym(std::ptr::null_mut(), c"getrandom".as_ptr()) };
        if ptr.is_null() {
            return None;
        }
        unsafe { std::mem::transmute::<*mut std::ffi::c_void, GetRandom>(ptr) }
    };
    #[cfg(target_env = "musl")]
    let read: GetRandom = getrandom;
    // SAFETY: a zero-length probe consumes no entropy and needs no storage.
    if unsafe { read(std::ptr::dangling_mut(), 0, 0) } < 0
        && matches!(std::io::Error::last_os_error().raw_os_error(), Some(1 | 38))
    {
        // EPERM under a restricted system or ENOSYS on an older kernel.
        return None;
    }
    Some(read)
}

#[cfg(target_os = "linux")]
#[cold]
fn fallback(bytes: &mut [u8; 16]) {
    use std::{
        fs::File,
        io::{Error, ErrorKind, Read},
        os::fd::AsRawFd,
        sync::OnceLock,
    };
    #[repr(C)]
    struct PollFd {
        fd: i32,
        events: i16,
        revents: i16,
    }
    unsafe extern "C" {
        fn poll(fds: *mut PollFd, count: usize, timeout: i32) -> i32;
    }
    static RANDOM: OnceLock<File> = OnceLock::new();
    let mut device = RANDOM.get_or_init(|| {
        // Wait until the kernel entropy pool is ready before reading urandom.
        let file = File::open("/dev/random").expect("could not open /dev/random");
        let mut fd = PollFd {
            fd: file.as_raw_fd(),
            events: 1,
            revents: 0,
        };
        loop {
            // SAFETY: one live pollfd for the duration of this blocking call.
            let rc = unsafe { poll(&mut fd, 1, -1) };
            if rc == 1 && fd.revents & 1 != 0 {
                break;
            }
            if rc >= 0 || Error::last_os_error().kind() != ErrorKind::Interrupted {
                panic!("could not wait for /dev/random");
            }
        }
        File::open("/dev/urandom").expect("could not open /dev/urandom")
    });
    device
        .read_exact(bytes)
        .expect("could not retrieve random bytes for uuid");
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
#[inline]
pub(super) fn fill(bytes: &mut [u8; 16]) {
    #[cfg(target_os = "linux")]
    static SOURCE: std::sync::OnceLock<Option<GetRandom>> = std::sync::OnceLock::new();
    #[cfg(target_os = "linux")]
    let Some(read) = *SOURCE.get_or_init(source) else {
        return fallback(bytes);
    };
    #[cfg(target_os = "freebsd")]
    let read: GetRandom = getrandom;
    let mut rest = bytes.as_mut_slice();
    while !rest.is_empty() {
        // SAFETY: getrandom writes at most the remaining slice length.
        let n = unsafe { read(rest.as_mut_ptr(), rest.len(), 0) };
        if n > 0 {
            rest = &mut rest[n as usize..];
        } else {
            let err = std::io::Error::last_os_error();
            if n == 0 || err.kind() != std::io::ErrorKind::Interrupted {
                panic!("could not retrieve random bytes for uuid: {err}");
            }
        }
    }
}

#[cfg(all(
    unix,
    not(any(target_os = "freebsd", target_os = "linux", target_vendor = "apple"))
))]
pub(super) fn fill(bytes: &mut [u8; 16]) {
    use std::io::Read;
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(bytes))
        .expect("could not retrieve random bytes for uuid");
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn legacy_kernel_source_reads_fresh_bytes() {
    let mut a = [0; 16];
    let mut b = [0; 16];
    fallback(&mut a);
    fallback(&mut b);
    assert_ne!(a, b);
}
