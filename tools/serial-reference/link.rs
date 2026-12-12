use super::*;

// A request and its response cross the OS in both directions. The peer
// runs on this thread so scheduling of a second thread cannot bias results.
struct Loop<T, P> {
    port: T,
    peer: P,
    board: Replay,
}
impl<T: Read, P> Read for Loop<T, P> {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        self.port.read(data)
    }
}
impl<T: Write, P: Read + Write> Write for Loop<T, P> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.port.write_all(data)?;
        let mut command = [0; 2];
        self.peer.read_exact(&mut command)?;
        assert_eq!(command, data);
        self.board.write_all(&command)?;
        let mut reply = [0; 256];
        let count = self.board.read(&mut reply)?;
        self.peer.write_all(&reply[..count])?;
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.port.flush()
    }
}

fn exercise<T: Read + Write, P: Read + Write, U: Read + Write, Q: Read + Write>(
    port: T,
    peer: P,
    other: U,
    remote: Q,
    n: usize,
) {
    let mut a = Loop {
        port,
        peer,
        board: Replay::new(32, 256),
    };
    let mut b = Loop {
        port: other,
        peer: remote,
        board: Replay::new(32, 256),
    };
    fn raw(io: &mut (impl Read + Write)) {
        let mut buf = [0; 256];
        io.write_all(b"v\n").unwrap();
        let mut used = 0;
        while used == 0 || buf[used - 1] != b'\n' {
            let got = io.read(&mut buf[used..]).unwrap();
            assert!(got > 0);
            used += got;
        }
        black_box(&buf[..used]);
    }
    compare("transport", n, || raw(&mut a), || raw(&mut b));
    sessions("poll-32", n, a, b);
}

#[cfg(windows)]
pub fn run() {
    use std::fs::File;
    use std::os::windows::io::{FromRawHandle, OwnedHandle, RawHandle};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreatePipe(
            r: *mut RawHandle,
            w: *mut RawHandle,
            options: *const (),
            capacity: u32,
        ) -> i32;
    }
    fn pipe() -> (OwnedHandle, OwnedHandle) {
        let (mut r, mut w) = (std::ptr::null_mut(), std::ptr::null_mut());
        assert_ne!(
            unsafe { CreatePipe(&mut r, &mut w, std::ptr::null(), 4096) },
            0
        );
        unsafe {
            (
                OwnedHandle::from_raw_handle(r),
                OwnedHandle::from_raw_handle(w),
            )
        }
    }
    struct Pair<T>(T, T);
    impl<T: Read> Read for Pair<T> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.0.read(buf)
        }
    }
    impl<T: Write> Write for Pair<T> {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.1.write(data)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.1.flush()
        }
    }
    fn link<T>(wrap: impl Fn(OwnedHandle) -> T) -> (Pair<T>, Pair<File>) {
        let (r, writer) = pipe();
        let (reader, w) = pipe();
        (Pair(wrap(r), wrap(w)), Pair(reader.into(), writer.into()))
    }
    let (a, p) = link(|h| {
        use std::os::windows::io::IntoRawHandle;
        Box::new(unsafe { serialport::COMPort::from_raw_handle(h.into_raw_handle()) })
            as Box<dyn serialport::SerialPort>
    });
    let (b, q) = link(deadlib_serial::Port::from_pipe);
    exercise(a, p, b, q, 5000);
}

#[cfg(target_os = "linux")]
pub fn run() {
    use std::fs::File;
    use std::os::fd::FromRawFd;
    use std::ptr::null_mut;
    #[link(name = "util")]
    unsafe extern "C" {
        fn openpty(master: *mut i32, slave: *mut i32, name: *mut u8, t: *mut (), w: *mut ())
        -> i32;
    }
    fn pair() -> (File, File, String) {
        let (mut m, mut s) = (0, 0);
        unsafe {
            assert_eq!(
                openpty(&mut m, &mut s, null_mut(), null_mut(), null_mut()),
                0
            );
            let name = std::fs::read_link(format!("/proc/self/fd/{s}")).unwrap();
            (
                File::from_raw_fd(m),
                File::from_raw_fd(s),
                name.into_os_string().into_string().unwrap(),
            )
        }
    }
    let (m1, _s1, p1) = pair();
    let (m2, _s2, p2) = pair();
    let old = || {
        let port = serialport::new(&p1, 115200)
            .timeout(std::time::Duration::from_millis(20))
            .dtr_on_open(true)
            .open()
            .unwrap();
        port.clear(serialport::ClearBuffer::Input).unwrap();
        port
    };
    let new = || {
        let port = deadlib_serial::Port::open_115200(&p2, 20).unwrap();
        port.clear_input().unwrap();
        port
    };
    compare(
        "open-clear-close",
        250,
        || {
            black_box(old());
        },
        || {
            black_box(new());
        },
    );
    let a = old();
    let b = new();
    compare(
        "heartbeat",
        5000,
        || {
            black_box(a.bytes_to_read().unwrap());
        },
        || {
            black_box(b.bytes_to_read().unwrap());
        },
    );
    exercise(a, m1, b, m2, 300);
}
