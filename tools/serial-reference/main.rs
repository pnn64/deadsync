//! Compare the original driver and protocol to the current checkout.
#[allow(dead_code)]
mod after;
#[cfg(feature = "allocations")]
mod allocations;
#[allow(dead_code)]
mod before;
#[cfg(feature = "allocations")]
use allocations::compare;
#[cfg(not(feature = "allocations"))]
mod cycles;
#[cfg(not(feature = "allocations"))]
use cycles::compare;
mod link;
use std::hint::black_box;
use std::io::{self, Read, Write};

struct Replay {
    thresholds: Vec<u8>,
    readings: Vec<u8>,
    start: usize,
    command: u8,
    chunk: usize,
}

impl Replay {
    fn new(count: usize, chunk: usize) -> Self {
        let mut t = String::from("t");
        let mut v = String::from("v");
        for i in 0..count {
            t.push_str(" 512");
            v.push_str(&format!(" {}", (i * 197 % 1031) as i32 - 7));
        }
        t.push_str("\r\n");
        v.push_str("\r\n");
        Self {
            thresholds: t.into_bytes(),
            readings: v.into_bytes(),
            start: 0,
            command: 0,
            chunk,
        }
    }
}
impl Write for Replay {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        assert!(matches!(bytes, b"v\n" | b"t\n"));
        self.command = bytes[0];
        self.start = 0;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl Read for Replay {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        let source = if self.command == b't' {
            &self.thresholds
        } else {
            &self.readings
        };
        let count = bytes.len().min(source.len() - self.start).min(self.chunk);
        bytes[..count].copy_from_slice(black_box(&source[self.start..][..count]));
        self.start += count;
        Ok(count)
    }
}

fn sessions(label: &str, n: usize, old: impl Read + Write, new: impl Read + Write) {
    let mut a = before::Session::connect(old, before::Protocol::Modern).unwrap();
    let mut b = after::Session::connect(new, after::Protocol::Modern).unwrap();
    assert_eq!(a.thresholds, b.thresholds);
    assert_eq!(a.values, b.values);
    compare(
        label,
        n,
        || {
            a.poll_values().unwrap();
            black_box(a.values.as_slice());
        },
        || {
            b.poll_values().unwrap();
            black_box(b.values.as_slice());
        },
    );
    assert_eq!(a.values, b.values);
}

fn main() {
    #[cfg(feature = "allocations")]
    println!("case,version,n,allocations,bytes,reallocations,growth_bytes,live_delta,peak_bytes");
    #[cfg(not(feature = "allocations"))]
    println!("case,pair,n,old_cycles,new_cycles,old_ns,new_ns");
    let mut a: Vec<_> = serialport::available_ports()
        .unwrap()
        .into_iter()
        .map(|p| {
            let usb = match p.port_type {
                serialport::SerialPortType::UsbPort(u) => {
                    Some((u.vid, u.pid, u.serial_number, u.manufacturer, u.product))
                }
                _ => None,
            };
            (p.port_name, usb)
        })
        .collect();
    let mut b: Vec<_> = deadlib_serial::available_ports()
        .unwrap()
        .into_iter()
        .map(|p| {
            let usb = match p.port_type {
                deadlib_serial::SerialPortType::UsbPort(u) => {
                    Some((u.vid, u.pid, u.serial_number, u.manufacturer, u.product))
                }
                _ => None,
            };
            (p.port_name, usb)
        })
        .collect();
    a.sort();
    b.sort();
    assert_eq!(a, b);
    #[cfg(windows)]
    compare(
        "cold-discovery",
        3,
        || {
            black_box(serialport::available_ports().unwrap());
        },
        || {
            deadlib_serial::reset_classes();
            black_box(deadlib_serial::available_ports().unwrap());
        },
    );
    compare(
        "discovery",
        6,
        || {
            black_box(serialport::available_ports().unwrap());
        },
        || {
            black_box(deadlib_serial::available_ports().unwrap());
        },
    );
    let mut old = Replay::new(32, 256);
    let mut new = Replay::new(32, 256);
    compare(
        "connect-replay-32",
        3000,
        || {
            black_box(before::Session::connect(&mut old, before::Protocol::Modern).unwrap());
        },
        || {
            black_box(after::Session::connect(&mut new, after::Protocol::Modern).unwrap());
        },
    );
    for (count, chunk) in [
        (4, 256),
        (16, 256),
        (32, 256),
        (32, 1),
        (32, 12),
        (255, 256),
    ] {
        sessions(
            &format!("replay-{count}-{chunk}"),
            160000 / count,
            Replay::new(count, chunk),
            Replay::new(count, chunk),
        );
    }
    link::run();
}
