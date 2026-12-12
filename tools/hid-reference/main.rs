#[cfg(feature = "allocations")]
mod allocations;
#[cfg(feature = "allocations")]
use allocations::compare;
#[cfg(not(feature = "allocations"))]
mod cycles;
#[cfg(not(feature = "allocations"))]
use cycles::compare;
use std::hint::black_box;

macro_rules! paired {
    ($label:literal, $n:expr, $a:expr, $b:expr, |$dev:ident| $body:expr) => {
        compare(
            $label,
            $n,
            || {
                let $dev = &mut $a;
                black_box($body);
            },
            || {
                let $dev = &mut $b;
                black_box($body);
            },
        );
    };
}
macro_rules! snapshot {
    ($api:expr) => {
        $api.device_list()
            .map(|d| {
                (
                    d.path().to_owned(),
                    d.vendor_id(),
                    d.product_id(),
                    d.release_number(),
                    d.manufacturer_string().map(str::to_owned),
                    d.product_string().map(str::to_owned),
                    d.serial_number().map(str::to_owned),
                    d.interface_number(),
                    d.usage_page(),
                    d.usage(),
                    format!("{:?}", d.bus_type()),
                )
            })
            .collect::<Vec<_>>()
    };
}
fn main() {
    #[cfg(feature = "allocations")]
    println!("label,side,n,calls,bytes,reallocs,growth,live,peak");
    #[cfg(not(feature = "allocations"))]
    println!("label,pair,n,old_cycles,new_cycles,old_ns,new_ns");
    let mut a = before::HidApi::new().unwrap();
    let mut b = after::HidApi::new().unwrap();
    assert!(snapshot!(a) == snapshot!(b), "HID snapshots differ");
    if std::env::var_os("HID_FIXTURE").is_some() {
        let v = snapshot!(b);
        assert_eq!(v.len(), 3);
        assert_eq!(
            (v[0].1, v[0].2, v[0].3, v[0].7, v[0].8, v[0].9),
            (0x483, 0x5750, 0x123, 0, 0xff00, 1)
        );
        assert_eq!((v[1].8, v[1].9), (1, 5));
        assert_eq!(v[2].10, "Bluetooth");
    }
    eprintln!("{} interfaces", a.device_list().count());
    paired!(
        "refresh",
        if cfg!(windows) {
            3
        } else if std::env::var_os("HID_FIXTURE").is_some() {
            20
        } else {
            200
        },
        a,
        b,
        |dev| dev.refresh_devices().unwrap()
    );
    assert!(snapshot!(a) == snapshot!(b));
    #[cfg(windows)]
    {
        let mut a = before::ReportIo::new(65).unwrap();
        let mut b = after::ReportIo::new(65).unwrap();
        let mut x = [0; 65];
        let mut y = x;
        for len in (0..=96).chain((0..=96).rev()) {
            let input = &[7; 96][..len];
            a.fill(input);
            b.fill(input);
            assert_eq!(a.bytes(), b.bytes());
            for count in 0..=66 {
                assert_eq!(
                    before::copy_input_report(a.bytes(), count, &mut x),
                    after::copy_input_report(b.bytes(), count, &mut y)
                );
                assert_eq!(x, y);
            }
        }
        for len in 0..=65 {
            let mut input = [1; 65];
            for id in [0, 1] {
                input[0] = id;
                for out in 0..=65 {
                    assert_eq!(
                        before::copy_input_report(&input, len, &mut x[..out]),
                        after::copy_input_report(&input, len, &mut y[..out])
                    );
                    assert_eq!(x, y);
                }
            }
        }
        let input = [5; 49];
        paired!("pad49", 500000, a, b, |dev| {
            dev.fill(black_box(&input));
            black_box(dev.bytes());
        });
        compare(
            "copy65",
            500000,
            || {
                black_box(before::copy_input_report(
                    black_box(a.bytes()),
                    65,
                    black_box(&mut x),
                ));
            },
            || {
                black_box(after::copy_input_report(
                    black_box(b.bytes()),
                    65,
                    black_box(&mut y),
                ));
            },
        );
    }
    #[cfg(target_os = "linux")]
    {
        use std::{ffi::CString, os::fd::AsRawFd};
        let (rx, _tx) = std::io::pipe().unwrap();
        let path = CString::new(format!("/proc/self/fd/{}", rx.as_raw_fd())).unwrap();
        let mut a = a.open_path(&path).unwrap();
        let mut b = b.open_path(&path).unwrap();
        a.set_blocking_mode(false).unwrap();
        b.set_blocking_mode(false).unwrap();
        let mut buf = [0; 65];
        assert_eq!(a.read_timeout(&mut buf, 1).unwrap(), 0);
        assert_eq!(b.read_timeout(&mut buf, 1).unwrap(), 0);
        assert_eq!(
            a.write(&[]).unwrap_err().to_string(),
            b.write(&[]).unwrap_err().to_string()
        );
        for len in [1, 8, 32, 63, 64, 65] {
            for id in [0, 7] {
                let mut x = [id; 65];
                let mut y = x;
                assert_eq!(
                    a.get_feature_report(&mut x[..len]).unwrap(),
                    b.get_feature_report(&mut y[..len]).unwrap()
                );
                assert_eq!(x, y);
                assert_eq!(x[0], id);
                a.send_feature_report(&x[..len]).unwrap();
                b.send_feature_report(&y[..len]).unwrap();
                assert_eq!(
                    a.get_report_descriptor(&mut x[..len]).unwrap(),
                    b.get_report_descriptor(&mut y[..len]).unwrap()
                );
                assert_eq!(x, y);
            }
        }
        let short = [0xaa; 65];
        assert_eq!(
            a.send_feature_report(&short).unwrap_err().to_string(),
            b.send_feature_report(&short).unwrap_err().to_string()
        );
        paired!("features65", 100000, a, b, |dev| {
            let mut data = [9; 65];
            dev.send_feature_report(black_box(&data)).unwrap();
            let n = dev.get_feature_report(black_box(&mut data)).unwrap();
            black_box((n, data))
        });
        paired!("poll", 20000, a, b, |dev| dev
            .read(black_box(&mut [0; 65]))
            .unwrap());
        for len in [1, 8, 32, 49, 64, 65] {
            let report = &[7; 65][..len];
            assert_eq!(
                a.write(report).unwrap(),
                b.read_timeout(&mut buf, 20).unwrap()
            );
            assert_eq!(report, &buf[..len]);
            assert_eq!(
                b.write(report).unwrap(),
                a.read_timeout(&mut buf, 20).unwrap()
            );
            assert_eq!(report, &buf[..len]);
        }
        paired!("write_read65", 5000, a, b, |dev| {
            let n = dev.write(black_box(&[5; 65])).unwrap();
            let mut out = [0; 65];
            let got = dev.read_timeout(&mut out, 0).unwrap();
            black_box((n, got, out))
        });
    }
}

// Simulate the hidraw descriptor and feature ioctls for the anonymous pipe.
// Poll, read and write still go through the kernel.
#[cfg(target_os = "linux")]
#[unsafe(no_mangle)]
unsafe extern "C" fn __wrap_ioctl(fd: i32, req: usize, arg: *mut i32) -> i32 {
    unsafe extern "C" {
        fn __real_ioctl(fd: i32, req: usize, ...) -> i32;
    }
    if req == 0x80044801 {
        unsafe { arg.write(64) };
        0
    } else if req == 0x90044802 {
        unsafe {
            assert_eq!(arg.read(), 64);
            arg.add(1).cast::<u8>().write_bytes(0x55, 64);
        }
        0
    } else if req & 0xc000ffff == 0xc0004807 {
        let n = (req >> 16) & 0x3fff;
        if n > 1 {
            unsafe { arg.cast::<u8>().add(1).write_bytes(0xbb, n - 1) }
        }
        n as i32
    } else if req & 0xc000ffff == 0xc0004806 {
        let n = ((req >> 16) & 0x3fff) as i32;
        n - i32::from(n != 0 && unsafe { arg.cast::<u8>().read() } == 0xaa)
    } else {
        unsafe { __real_ioctl(fd, req, arg) }
    }
}
