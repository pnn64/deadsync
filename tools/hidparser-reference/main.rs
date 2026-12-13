//! Compile only the descriptor, cache and input-event path from each revision.
#![allow(dead_code)]
#[cfg(feature = "allocations")]
mod allocations;
mod new;
mod new_cache;
mod old;
mod old_cache;
#[cfg(feature = "allocations")]
use allocations::compare;
#[cfg(not(feature = "allocations"))]
mod cycles;
#[cfg(not(feature = "allocations"))]
use cycles::compare;

use deadlib_platform::input::{PadDir, PadEvent, PadId};
use std::{hint::black_box, ops::Range, time::Instant};

type Layout = (Option<u8>, usize, Vec<(usize, u32, Range<u32>, i32, i32)>);
include!("edges.rs");

#[derive(Clone, Copy)]
struct BackendHost(Instant);
impl BackendHost {
    fn sample_time(self) -> (Instant, u64) {
        (self.0, 222)
    }
}

const GAMEPAD: &[u8] = &[
    5, 1, 9, 5, 0xa1, 1, 5, 9, 0x19, 1, 0x29, 16, 0x15, 0, 0x25, 1, 0x75, 1, 0x95, 16, 0x81, 2, 5,
    1, 0x19, 0x30, 0x29, 0x33, 0x25, 255, 0x75, 8, 0x95, 4, 0x81, 2, 9, 0x39, 0x25, 7, 0x75, 4,
    0x95, 1, 0x81, 0x42, 0x19, 0x90, 0x29, 0x93, 0x25, 1, 0x75, 1, 0x95, 4, 0x81, 2, 0xc0,
];
const AXES: &[u8] = &[
    5, 1, 9, 4, 0xa1, 1, 0x75, 3, 0x95, 1, 0x81, 1, 0x19, 0x30, 0x29, 0x35, 0x16, 0, 248, 0x26,
    255, 7, 0x75, 12, 0x95, 6, 0x81, 2, 0xc0,
];
const BUTTONS: &[u8] = &[
    5, 1, 9, 8, 0xa1, 1, 5, 9, 0x19, 1, 0x29, 64, 0x15, 0, 0x25, 1, 0x75, 1, 0x95, 64, 0x81, 2,
    0xc0,
];

fn numbered() -> Vec<u8> {
    let mut desc = Vec::new();
    for id in [4, 2, 1, 3] {
        desc.extend([0x85, id]);
        desc.extend(GAMEPAD);
    }
    desc
}

fn verify(desc: &[u8], samples: usize, host: BackendHost) -> usize {
    let (mut a, mut b) = match (old::Probe::parse(desc), new::Probe::parse(desc)) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(a), Err(b)) if a == b => return 0,
        (a, b) => panic!("descriptor {desc:02x?}: {:?} vs {:?}", a.err(), b.err()),
    };
    let layout = a.layout();
    assert_eq!(layout, b.layout(), "descriptor {desc:02x?}");
    let mut compared = 0;
    let longest = layout
        .iter()
        .map(|(id, n, _)| n + usize::from(id.is_some()))
        .max()
        .unwrap_or(0);
    for (index, (id, len, _)) in layout.into_iter().enumerate() {
        let start = usize::from(id.is_some());
        // FreeBSD passes the entire device buffer plus a separate byte count.
        let mut data = vec![id.unwrap_or_default(); longest];
        let mut seed = 193u32;
        for i in 0..samples {
            for byte in &mut data[start..start + len] {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                *byte = match i {
                    0 | 1 => 0,
                    2 => 255,
                    3 => 128,
                    _ => (seed >> 24) as u8,
                };
            }
            let payload = &data[start..start + len];
            assert_eq!(
                a.values(index, payload),
                b.values(index, payload),
                "{desc:02x?} {payload:02x?}"
            );
            let read = if i == 4 {
                (start + len).saturating_sub(1)
            } else {
                start + len
            };
            let mut left = Vec::new();
            let mut right = Vec::new();
            let x = a.feed_len(&data, read, host, |e| left.push(e));
            let y = b.feed_len(&data, read, host, |e| right.push(e));
            assert_eq!(x, y);
            assert_eq!(
                format!("{left:?}"),
                format!("{right:?}"),
                "{desc:02x?} {data:02x?}"
            );
            compared += 1;
        }
    }
    compared
}

fn main() {
    let host = BackendHost(Instant::now());
    let multi = numbered();
    let two = &multi[..multi.len() / 2];
    let mut tiny = BUTTONS.to_vec();
    tiny[BUTTONS.len() - 4] = 8;
    let mut long = GAMEPAD.to_vec();
    long.extend([0x75, 8, 0x95, 32, 0x81, 1]); // 32 more bytes of padding
    let cases = [
        ("tiny", tiny.as_slice()),
        ("long", long.as_slice()),
        ("pad", GAMEPAD),
        ("axes", AXES),
        ("buttons", BUTTONS),
        ("numbered", multi.as_slice()),
        ("scan", two),
    ];
    if std::env::args().nth(1).as_deref() == Some("verify") {
        let mut count = 0;
        let mut feeds = 0;
        let mut test = |desc: &[u8], n| {
            count += 1;
            feeds += verify(desc, n, host);
        };
        for (_, desc) in cases {
            test(desc, 256);
            for end in 0..desc.len() {
                test(&desc[..end], 2);
            }
        }
        for item in 0..=255 {
            test(&[item], 0);
            let mut d = GAMEPAD.to_vec();
            d.extend([item, 1, 1, 1, 1]);
            test(&d, 0);
        }
        for width in 1..=64 {
            for offset in 0..8 {
                for signed in [false, true] {
                    let mut d = vec![
                        5, 1, 9, 5, 0xa1, 1, 0x75, offset, 0x95, 1, 0x81, 1, 9, 0x30, 0x75, width,
                    ];
                    if signed {
                        d.extend([0x17, 0, 0, 0, 128, 0x27, 255, 255, 255, 127])
                    } else {
                        d.extend([0x15, 0, 0x25, 255])
                    }
                    d.extend([0x81, 2, 0xc0]);
                    test(&d, 64);
                }
            }
        }
        // Exercise local resets, report ordering, usage-page precedence,
        // nested collection membership, invalid report tails and push/pop.
        let mut seed = 0x3491_8923u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 24) as u8
        };
        for _ in 0..4096 {
            let mut d = vec![
                5,
                1,
                9,
                [2, 4, 5, 8][(next() % 4) as usize],
                0xa1,
                1,
                0x15,
                0,
                0x25,
                1,
            ];
            for _ in 0..6 {
                match next() % 10 {
                    0 => d.extend([0x85, next() % 4]),
                    1 => d.extend([0x86, next() % 4, 1]),
                    2 => d.extend([0xa4, 5, 9, 0xb4]),
                    3 => d.extend([0x0b, 5, 0, 1, 0, 0xa1, 1]),
                    4 => d.push(0xc0),
                    5 => d.extend([0x15, 0x80, 0x25, 127]),
                    6 => d.extend([0x15, 0, 0x25, 0]),
                    7 => d.extend([0x15, 0, 0x25, 255]),
                    _ => d.extend([5, 1]),
                }
                d.extend([0x75, 1 + next() % 32, 0x95, next() % 6]);
                match next() % 8 {
                    0 => d.extend([0x0b, next(), 0, 9, 0]),
                    1 => d.extend([0x19, next() % 4, 0x29, next() % 4]),
                    2 => d.extend([0x29, 3, 0x19, 1, 9, 0x90]),
                    3 => d.extend([9, 0x39, 9, 0x91]),
                    4 => d.extend([0x39, 3, 0x79, 2, 9, 0x30]),
                    5 => d.extend([0x19, 0x90, 0x29, 0x93]),
                    6 => d.extend([9, next()]),
                    _ => (),
                }
                d.extend([
                    [0x81, 0x81, 0x81, 0x81, 0x91, 0xb1][(next() % 6) as usize],
                    [0, 1, 2, 2, 2, 3, 0x42][(next() % 7) as usize],
                ]);
            }
            test(&d, 12);
        }
        println!("{count} descriptors, {feeds} report comparisons");
        return;
    }
    for (name, desc) in cases {
        compare(
            &format!("parse_{name}"),
            128,
            || drop(black_box(old::Probe::parse(black_box(desc)).unwrap())),
            || drop(black_box(new::Probe::parse(black_box(desc)).unwrap())),
        );
        let mut a = old::Probe::parse(desc).unwrap();
        let mut b = new::Probe::parse(desc).unwrap();
        let layout = a.layout();
        let &(id, len, _) = layout.last().unwrap();
        let start = usize::from(id.is_some());
        let mut buf = vec![0; len + start];
        if let Some(id) = id {
            buf[0] = id;
        }
        let mut alt = buf.clone();
        alt[start..].fill(0x55);
        let mut left = [buf.as_slice(), alt.as_slice()].into_iter().cycle();
        let mut right = left.clone();
        compare(
            &format!("decode_{name}"),
            1024,
            || {
                black_box(a.feed(black_box(left.next().unwrap()), host, |e| {
                    black_box(e);
                }));
            },
            || {
                black_box(b.feed(black_box(right.next().unwrap()), host, |e| {
                    black_box(e);
                }));
            },
        );
        compare(
            &format!("duplicate_{name}"),
            8192,
            || {
                black_box(a.feed(black_box(alt.as_slice()), host, |e| {
                    black_box(e);
                }));
            },
            || {
                black_box(b.feed(black_box(alt.as_slice()), host, |e| {
                    black_box(e);
                }));
            },
        );
    }
}
