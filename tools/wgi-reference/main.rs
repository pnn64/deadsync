#![allow(dead_code)]
#[cfg(feature = "allocations")]
mod allocations;
mod fixture;
mod new;
mod old;
#[cfg(feature = "allocations")]
use allocations::compare;
#[cfg(not(feature = "allocations"))]
mod cycles;
#[cfg(not(feature = "allocations"))]
use cycles::compare;
use deadlib_input_native::{
    BackendHost, GpSystemEvent, InputThreadPolicy, PadBackend, PadOrderBackend, emit_dir_edges,
    uuid_from_bytes,
};
use deadlib_platform::input::PadEvent;
use fixture::{Device, Frame};
use std::{hint::black_box, time::Instant};
use windows::Foundation::EventHandler;
use windows::Gaming::Input::RawGameController;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::core::Interface;

fn sink(e: PadEvent) {
    black_box(e);
}
fn normalized(mut e: PadEvent, base: Instant) -> PadEvent {
    match &mut e {
        PadEvent::RawAxis { timestamp, .. }
        | PadEvent::RawButton { timestamp, .. }
        | PadEvent::Dir { timestamp, .. } => *timestamp = base,
    }
    e
}
fn verify() {
    println!("delegate IID {:?}", EventHandler::<RawGameController>::IID);
    let list = old::live();
    println!("Live controllers {}", list.len());
    assert_eq!(list, new::live());
    assert_eq!(old::enumerate(), new::enumerate());
    let pad = Device::new(true, &[]);
    for text in [
        vec![],
        vec![0, 65, 66],
        vec![0xd876, 65, 0xdc00],
        "X - \u{1f3b5}".encode_utf16().collect(),
        vec![65; 1024],
    ] {
        let raw = Device::new(false, &text);
        let x = old::Probe::new(&pad, &raw, 0, 0, 0);
        let y = new::Probe::new(&pad, &raw, 0, 0, 0);
        let want = Some(uuid_from_bytes(String::from_utf16_lossy(&text).as_bytes()));
        assert_eq!(x.metadata(), y.metadata());
        assert_eq!(x.uuid(), want);
        assert_eq!(y.uuid(), want);
        for _ in 0..100 {
            x.notify();
            y.notify();
            x.notify_removed();
            y.notify_removed();
        }
    }
    let base = Instant::now();
    for (b, s, a) in [(0, 0, 0), (1, 1, 1), (12, 1, 4), (32, 2, 8)] {
        let raw = Device::new(false, &[]);
        let mut x = old::Probe::new(&pad, &raw, b, s, a);
        let mut y = new::Probe::new(&pad, &raw, b, s, a);
        for i in 0..4096 {
            if i % 7 != 2 {
                let mut f = Frame::from_seed(i * 17);
                f.failed = i % 19 == 0;
                if i % 3 == 0 {
                    f.pad.timestamp = i * 1000;
                }
                pad.set(f);
                raw.set(f);
            }
            let mut l = Vec::new();
            let mut r = Vec::new();
            x.mapped(|e| l.push(normalized(e, base)));
            y.mapped(|e| r.push(normalized(e, base)));
            x.raw(|e| l.push(normalized(e, base)));
            y.raw(|e| r.push(normalized(e, base)));
            assert_eq!(format!("{l:?}"), format!("{r:?}"), "case {i}");
        }
    }
    println!("32768 pump comparisons passed");
}
fn main() {
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.unwrap();
    if std::env::args().nth(1).as_deref() == Some("verify") {
        return verify();
    }
    let pad = Device::new(true, &[]);
    let raw = Device::new(
        false,
        &"\\\\?\\HID#VID_1234&PID_5678#01#{11111111-2222-3333-4444-555555555555}"
            .encode_utf16()
            .collect::<Vec<_>>(),
    );
    let mut a = old::Probe::new(&pad, &raw, 16, 1, 6);
    let mut b = new::Probe::new(&pad, &raw, 16, 1, 6);
    macro_rules! polls {
        ($name:literal,$device:ident,$method:ident) => {{
            for (case, change) in [("idle", false), ("changed", true), ("failure", false)] {
                $device.set(Frame {
                    failed: case == "failure",
                    ..Frame::default()
                });
                $device.at.set(0);
                compare(
                    &format!("{}_{}", $name, case),
                    16384,
                    || {
                        if change {
                            $device.at.set($device.at.get() ^ 1)
                        }
                        a.$method(sink)
                    },
                    || {
                        if change {
                            $device.at.set($device.at.get() ^ 1)
                        }
                        b.$method(sink)
                    },
                );
            }
        }};
    }
    polls!("mapped", pad, mapped);
    polls!("raw", raw, raw);
    compare(
        "metadata",
        8192,
        || {
            black_box(a.metadata());
        },
        || {
            black_box(b.metadata());
        },
    );
    compare(
        "uuid",
        8192,
        || {
            black_box(a.uuid());
        },
        || {
            black_box(b.uuid());
        },
    );
    compare("setup", 4096, old::setup, new::setup);
    compare("hotplug", 8192, || a.notify(), || b.notify());
    compare(
        "enumerate",
        4096,
        || {
            black_box(old::enumerate());
        },
        || {
            black_box(new::enumerate());
        },
    );
}
