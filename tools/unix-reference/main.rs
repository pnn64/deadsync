#![allow(dead_code, unused_imports)]
#[cfg(not(feature = "baseline"))]
mod abi;
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
mod host_time;
mod new;
#[cfg(not(feature = "abi-only"))]
mod old;
#[cfg(all(
    not(feature = "baseline"),
    any(target_os = "linux", target_os = "freebsd")
))]
mod sys;
#[cfg(not(feature = "baseline"))]
mod tty;
#[cfg(not(feature = "baseline"))]
mod unix;

#[cfg(all(target_os = "linux", target_arch = "x86_64", feature = "allocations"))]
mod allocations;
#[cfg(all(
    target_os = "linux",
    target_arch = "x86_64",
    not(feature = "allocations")
))]
mod cycles;

#[cfg(all(target_os = "linux", target_arch = "x86_64", not(feature = "abi-only")))]
fn main() {
    #[cfg(feature = "allocations")]
    use allocations::compare;
    #[cfg(not(feature = "allocations"))]
    use cycles::compare;
    use std::{
        fs::File,
        hint::black_box,
        os::fd::{AsRawFd, FromRawFd},
        process::Command,
        ptr::null_mut,
    };
    let cmd = std::env::args().nth(1).unwrap();
    match cmd.as_str() {
        "exit-old" => old::immediate_exit(),
        "exit-new" => new::immediate_exit(),
        _ => {}
    }
    let verify = cmd == "verify";
    let null = File::open("/dev/null").unwrap();
    let mut master = -1;
    let mut slave = -1;
    assert_eq!(
        unsafe { libc::openpty(&mut master, &mut slave, null_mut(), null_mut(), null_mut()) },
        0
    );
    let (_master, tty) = unsafe { (File::from_raw_fd(master), File::from_raw_fd(slave)) };
    let get = || {
        let mut t = unsafe { std::mem::zeroed::<libc::termios>() };
        assert_eq!(unsafe { libc::tcgetattr(tty.as_raw_fd(), &mut t) }, 0);
        t
    };
    let initial = get();
    let snapshot = || {
        let t = get();
        (
            t.c_iflag,
            t.c_oflag,
            t.c_cflag,
            t.c_lflag,
            t.c_line,
            t.c_cc,
            unsafe { libc::cfgetispeed(&t) },
            unsafe { libc::cfgetospeed(&t) },
        )
    };
    let a = old::Watch::open();
    let b = new::Watch::open();
    let pid = std::process::id();
    if verify {
        assert_eq!(old::REQUESTS, new::REQUESTS);
        assert!(old::exists(pid) && new::exists(pid));
        assert!(!old::exists(i32::MAX as u32) && !new::exists(i32::MAX as u32));
        for mode in ["exit-old", "exit-new"] {
            let status = Command::new(std::env::current_exe().unwrap())
                .arg(mode)
                .status()
                .unwrap();
            assert_eq!(status.code(), Some(0));
        }
        assert_eq!(old::serial(&tty), None);
        let expected = snapshot();
        assert_eq!(
            unsafe { libc::tcsetattr(tty.as_raw_fd(), libc::TCSANOW, &initial) },
            0
        );
        assert_eq!(new::serial(&tty), None);
        assert_eq!(expected, snapshot());
        assert_eq!(expected.6, libc::B115200);
        assert_eq!(expected.7, libc::B115200);
        assert_eq!(new::serial(&null), Some(libc::ENOTTY));
        assert!(!new::axis(&null));
        let path = format!("probe-{pid}");
        let renamed = format!("{path}-renamed");
        for step in 0..4 {
            match step {
                0 => {
                    File::create_new(&path).unwrap();
                }
                1 => {
                    std::fs::set_permissions(
                        &path,
                        std::fs::metadata(&path).unwrap().permissions(),
                    )
                    .unwrap();
                }
                2 => std::fs::rename(&path, &renamed).unwrap(),
                _ => std::fs::remove_file(&renamed).unwrap(),
            }
            assert!(a.pending() && b.pending());
            a.drain();
            b.drain();
            assert!(!a.pending() && !b.pending());
        }
    }
    macro_rules! case {
        ($name:literal,$n:expr,$old:path,$new:path $(,$arg:expr)*) => {{
            if verify {
                assert_eq!($old($($arg),*), $new($($arg),*));
                println!("{} identical address = {}",$name, std::ptr::eq($old as *const (),$new as *const ()));
            } else {
                compare($name,$n,|| {black_box($old($($arg),*));},|| {black_box($new($($arg),*));});
            }
        }};
    }
    case!("exists", 2048, old::exists, new::exists, pid);
    case!("absent", 2048, old::exists, new::exists, i32::MAX as u32);
    case!("serial", 512, old::serial, new::serial, &tty);
    case!("not_tty", 2048, old::serial, new::serial, &null);
    case!("axis", 2048, old::axis, new::axis, &null);
    case!("clock", 2048, old::clock, new::clock, &null);
    if verify {
        println!(
            "drain identical address = {}",
            std::ptr::eq(
                old::Watch::drain as *const (),
                new::Watch::drain as *const ()
            )
        );
    } else {
        compare("drain", 2048, || a.drain(), || b.drain());
    }
    case!("watch", 4, old::setup, new::setup);
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64", not(feature = "abi-only"))))]
fn main() {}
