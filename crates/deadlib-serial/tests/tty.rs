#![cfg(target_os = "linux")]

use deadlib_serial::Port;
use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::FromRawFd;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

#[link(name = "util")]
unsafe extern "C" {
    fn openpty(
        master: *mut i32,
        slave: *mut i32,
        name: *mut u8,
        settings: *const (),
        size: *const (),
    ) -> i32;
}

fn pair() -> (File, File, String) {
    let (mut master, mut slave) = (-1, -1);
    // SAFETY: request two fresh descriptors, default line settings and no
    // pathname buffer. Resolve the name through the still-open descriptor.
    assert_eq!(
        unsafe { openpty(&mut master, &mut slave, null_mut(), null_mut(), null_mut()) },
        0
    );
    let path = std::fs::read_link(format!("/proc/self/fd/{slave}")).unwrap();
    unsafe {
        (
            File::from_raw_fd(master),
            File::from_raw_fd(slave),
            path.into_os_string().into_string().unwrap(),
        )
    }
}

#[test]
fn raw_binary_traffic_timeout_and_disconnect() {
    let (mut peer, _slave, path) = pair();
    let mut port = Port::open_115200(&path, 20).unwrap();
    let mut input = [0; 256];
    let start = Instant::now();
    assert_eq!(
        port.read(&mut input).unwrap_err().kind(),
        ErrorKind::TimedOut
    );
    assert!(start.elapsed() >= Duration::from_millis(19));
    // Include line terminators, XON, XOFF and high bits in both directions.
    let bytes: [u8; 256] = std::array::from_fn(|i| i as u8);
    port.write_all(&bytes).unwrap();
    port.flush().unwrap();
    peer.read_exact(&mut input).unwrap();
    assert_eq!(input, bytes);
    peer.write_all(&bytes).unwrap();
    let mut result = [0; 256];
    port.read_exact(&mut result).unwrap();
    assert_eq!(result, bytes);
    drop(peer);
    assert!(port.bytes_to_read().is_err());
    assert_eq!(
        port.read(&mut input).unwrap_err().kind(),
        ErrorKind::BrokenPipe
    );
}

#[test]
fn exclusive_open_and_non_consuming_heartbeat() {
    let (mut peer, _slave, path) = pair();
    let port = Port::open_115200(&path, 20).unwrap();
    assert!(Port::open_115200(&path, 20).is_err());
    peer.write_all(b"stale\n").unwrap();
    let deadline = Instant::now() + Duration::from_secs(1);
    while port.bytes_to_read().unwrap() != 6 {
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert_eq!(port.bytes_to_read().unwrap(), 6);
    port.clear_input().unwrap();
    assert_eq!(port.bytes_to_read().unwrap(), 0);
    drop(port);
    let _reopened = Port::open_115200(&path, 20).unwrap();
}

#[test]
fn explicit_non_tty_path_keeps_the_device_diagnostic() {
    let error = Port::open_115200("/dev/null", 20).err().unwrap();
    assert_eq!(error.to_string(), "Not a typewriter");
}
