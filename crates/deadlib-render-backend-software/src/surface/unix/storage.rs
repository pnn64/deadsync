//! Private framebuffer storage for wl_shm and MIT-SHM.
use std::{
    ffi::{c_char, c_void},
    fs::File,
    io,
    os::fd::FromRawFd,
    ptr,
    sync::atomic::{AtomicUsize, Ordering},
};

#[cfg_attr(target_os = "linux", link(name = "rt"))]
unsafe extern "C" {
    fn memfd_create(name: *const c_char, flags: u32) -> i32;
    fn fcntl(fd: i32, cmd: i32, ...) -> i32;
    fn shm_open(name: *const c_char, flags: i32, mode: u32) -> i32;
    fn shm_unlink(name: *const c_char) -> i32;
    fn mmap(
        addr: *mut c_void,
        len: usize,
        prot: i32,
        flags: i32,
        fd: i32,
        offset: i64,
    ) -> *mut c_void;
    fn munmap(addr: *mut c_void, len: usize) -> i32;
    fn snprintf(buf: *mut c_char, size: usize, format: *const c_char, ...) -> i32;
}

#[cfg(target_os = "freebsd")]
const F_ADD_SEALS: i32 = 19;
#[cfg(not(target_os = "freebsd"))]
const F_ADD_SEALS: i32 = 1033;
#[cfg(target_os = "freebsd")]
const CREATE_EXCLUSIVE: i32 = 0x200 | 0x800;
#[cfg(not(target_os = "freebsd"))]
const CREATE_EXCLUSIVE: i32 = 64 | 128;

pub(super) fn shared_file(bytes: usize) -> io::Result<File> {
    // MFD_CLOEXEC | MFD_ALLOW_SEALING. Keep growth possible but
    // disallow shrinking a live mapping or adding more seals.
    let fd = unsafe { memfd_create(c"deadsync-framebuffer".as_ptr(), 3) };
    let file = if fd >= 0 {
        let file = unsafe { File::from_raw_fd(fd) };
        if unsafe { fcntl(fd, F_ADD_SEALS, 3i32) } < 0 {
            return Err(io::Error::last_os_error());
        }
        file
    } else {
        fallback()?
    };
    file.set_len(bytes as u64)?;
    Ok(file)
}

#[cold]
fn fallback() -> io::Result<File> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    for _ in 0..16 {
        let mut name = [0 as c_char; 64];
        // The name contains at most 10 PID and 20 sequence digits.
        unsafe {
            snprintf(
                name.as_mut_ptr(),
                name.len(),
                c"/deadsync-fb-%u-%zu".as_ptr(),
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed),
            );
        }
        let fd = unsafe { shm_open(name.as_ptr(), 2 | CREATE_EXCLUSIVE, 0o600) };
        if fd >= 0 {
            let file = unsafe { File::from_raw_fd(fd) };
            if unsafe { shm_unlink(name.as_ptr()) } < 0 {
                return Err(io::Error::last_os_error());
            }
            return Ok(file);
        }
        let err = io::Error::last_os_error();
        if err.kind() != io::ErrorKind::AlreadyExists {
            return Err(err);
        }
    }
    Err(io::Error::from_raw_os_error(17))
}

pub(super) unsafe fn fb_map(fd: i32, bytes: usize) -> *mut u32 {
    // PROT_READ | PROT_WRITE, MAP_SHARED.
    let p = unsafe { mmap(ptr::null_mut(), bytes, 3, 1, fd, 0) };
    if p as isize == -1 {
        ptr::null_mut()
    } else {
        p.cast()
    }
}
pub(super) unsafe fn fb_unmap(p: *mut u32, bytes: usize) {
    unsafe {
        munmap(p.cast(), bytes);
    }
}
