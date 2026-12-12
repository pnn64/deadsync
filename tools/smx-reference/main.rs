#[cfg(feature = "allocations")]
mod allocations;
#[cfg(feature = "allocations")]
use allocations::compare;
#[cfg(not(feature = "allocations"))]
mod cycles;
#[cfg(not(feature = "allocations"))]
use cycles::compare;
use std::{cell::Cell, hint::black_box};

struct Reports(Cell<u16>);
macro_rules! reports {
    ($lib:ident) => {
        impl $lib::HidDevice for Reports {
            fn read(&self, _: &mut [u8]) -> Result<usize, $lib::SmxError> {
                Ok(0)
            }
            fn read_timeout(&self, b: &mut [u8], _: i32) -> Result<usize, $lib::SmxError> {
                let state = self.0.get().wrapping_add(1) & 511;
                self.0.set(state);
                b[0] = 3;
                b[1..3].copy_from_slice(&state.to_le_bytes());
                Ok(3)
            }
            fn write(&self, _: &[u8]) -> Result<usize, $lib::SmxError> {
                unreachable!()
            }
        }
    };
}
reports!(before);
reports!(after);

fn gif(w: u32, h: u32, n: usize, colors: u32) -> Vec<u8> {
    use image::{Delay, Frame, Rgba, RgbaImage, codecs::gif::GifEncoder};
    let mut out = Vec::new();
    let mut enc = GifEncoder::new(&mut out);
    for f in 0..n {
        let img = RgbaImage::from_fn(w, h, |x, y| {
            if y == h - 1 {
                return Rgba([
                    if x == 0 && (f == 0 || f == 2) { 255 } else { 0 },
                    0,
                    0,
                    255,
                ]);
            }
            let i = (x * 3 + y * 5 + f as u32) % colors;
            Rgba([
                (i * 11) as u8,
                (i * 17) as u8,
                (i * 9) as u8,
                if i == 0 { 0 } else { 255 },
            ])
        });
        enc.encode_frame(Frame::from_parts(
            img,
            0,
            0,
            Delay::from_numer_denom_ms([0, 10, 30, 40, 70, 100][f % 6], 1),
        ))
        .unwrap();
    }
    drop(enc);
    out
}
macro_rules! upload {
    ($lib:ident,$bytes:expr,$pad:expr,$kind:ident) => {
        $lib::prepare_upload($bytes, $pad, $lib::LightsType::$kind).map(|u| {
            u.commands
                .into_iter()
                .map(|c| match c {
                    $lib::UploadCommand::Packet(p) => (0, p),
                    $lib::UploadCommand::Delay(d) => (d, Vec::new()),
                })
                .collect::<Vec<_>>()
        })
    };
}
macro_rules! load {
    ($lib:ident,$bytes:expr) => {{
        let mut a = $lib::AnimationState::new();
        a.load($bytes, 0, $lib::LightsType::Released).unwrap();
        a.load($bytes, 1, $lib::LightsType::Pressed).unwrap();
        a
    }};
}
macro_rules! assembled {
    ($lib:ident,$raw:expr) => {{
        let mut a = $lib::PacketReassembler::new();
        for r in $raw {
            let packet = $lib::parse_report6(r).unwrap();
            black_box(a.push(&packet));
        }
        a.take_completed()
    }};
}
macro_rules! both {
    ($name:expr,$n:expr,|$lib:ident| $expr:expr) => {
        compare(
            $name,
            $n,
            || {
                use before as $lib;
                black_box($expr);
            },
            || {
                use after as $lib;
                black_box($expr);
            },
        );
    };
}
fn check() {
    let old = before::bench_poll(Box::new(Reports(Cell::new(0))));
    let new = after::bench_poll(Box::new(Reports(Cell::new(0))));
    for _ in 0..512 {
        assert_eq!(old.poll(1), new.poll(1));
        assert_eq!(old.input_state(), new.input_state());
    }
    let valid = gif(23, 24, 3, 5);
    for bytes in [
        &[][..],
        b"not a GIF",
        &valid[..9],
        &valid[..valid.len() - 1],
        &valid[..valid.len() / 2],
    ] {
        // The reference skips frame errors, even when its iterator returns
        // an error indefinitely on truncated input. Bound that probe.
        use image::AnimationDecoder;
        if let Ok(decoder) = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(bytes))
            && decoder.into_frames().take(64).count() == 64
        {
            eprintln!(
                "Reference GIF iterator did not stop after 64 reads ({} bytes)",
                bytes.len()
            );
            continue;
        }
        assert_eq!(
            upload!(before, bytes, 0, Released),
            upload!(after, bytes, 0, Released)
        );
        assert_eq!(
            before::AnimationState::new().load(bytes, 0, before::LightsType::Released),
            after::AnimationState::new().load(bytes, 0, after::LightsType::Released)
        );
    }
    let mut a = before::SmxDevice::new(0);
    let mut b = after::SmxDevice::new(0);
    let data: Vec<u8> = (0..=255).cycle().take(4096).collect();
    for n in (0..=512).chain([675, 1024, 4096]) {
        let cmd = &data[..n];
        assert_eq!(
            &before::build_command_packets(cmd)[..],
            &after::build_command_packets(cmd)[..]
        );
        assert_eq!(before::bench_serial(cmd), after::bench_serial(cmd));
    }
    for size in [864, 1350] {
        for mask in [[true, true], [false, true], [true, false], [false, false]] {
            for start in 0..=255 {
                let buf = &data[start..start + size];
                assert_eq!(before::bench_pack(buf, mask), after::bench_pack(buf, mask));
            }
        }
    }
    for n in (0..=255usize).chain((0..256).rev()) {
        for code in [b'G', b'g'] {
            let mut d = vec![code, n as u8];
            d.extend_from_slice(&data[n..2 * n]);
            assert_eq!(a.bench_config(&d), b.bench_config(&d));
            assert_eq!(a.bench_config(&d[..n]), b.bench_config(&d[..n]));
        }
        for flags in 0..=255u8 {
            let mut r = [0; 64];
            r[0] = 6;
            r[1] = flags;
            r[2] = n as u8;
            assert_eq!(
                before::parse_report6(&r).is_some(),
                after::parse_report6(&r).is_some()
            );
        }
    }
    for (w, h, n, c) in [
        (7, 8, 1, 2),
        (14, 15, 8, 7),
        (23, 24, 1, 2),
        (23, 24, 8, 7),
        (23, 24, 32, 12),
        (23, 24, 33, 12),
        (23, 24, 3, 21),
    ] {
        check_animation(gif(w, h, n, c));
    }
    for path in std::env::args_os().skip(2) {
        check_animation(std::fs::read(path).unwrap());
    }
}

fn check_animation(bytes: Vec<u8>) {
    for pad in 0..3 {
        assert_eq!(
            upload!(before, &bytes, pad, Released),
            upload!(after, &bytes, pad, Released)
        );
        assert_eq!(
            upload!(before, &bytes, pad, Pressed),
            upload!(after, &bytes, pad, Pressed)
        );
    }
    let mut old = before::AnimationState::new();
    let mut new = after::AnimationState::new();
    for pad in 0..3 {
        assert_eq!(
            old.load(&bytes, pad, before::LightsType::Released),
            new.load(&bytes, pad, after::LightsType::Released)
        );
        assert_eq!(
            old.load(&bytes, pad, before::LightsType::Pressed),
            new.load(&bytes, pad, after::LightsType::Pressed)
        );
    }
    for tick in 0..180u16 {
        let input = [tick * 3, tick * 5];
        assert_eq!(
            &old.build_frame(input)[..],
            &new.build_frame(input)[..],
            "tick {tick}"
        );
    }
}
fn main() {
    #[cfg(feature = "allocations")]
    println!("label,side,n,calls,bytes,reallocs,growth,live,peak");
    #[cfg(not(feature = "allocations"))]
    println!("label,pair,n,old_cycles,new_cycles,old_ns,new_ns");
    check();
    let old = before::bench_poll(Box::new(Reports(Cell::new(0))));
    let new = after::bench_poll(Box::new(Reports(Cell::new(0))));
    compare(
        "input3",
        500000,
        || {
            black_box((old.poll(1), old.input_state()));
        },
        || {
            black_box((new.poll(1), new.input_state()));
        },
    );
    let mut a = before::SmxDevice::new(0);
    let mut b = after::SmxDevice::new(0);
    let mut config = [13u8; 252];
    config[1] = 250;
    for (label, code) in [("config5", b'G'), ("config4", b'g')] {
        config[0] = code;
        compare(
            label,
            100000,
            || {
                black_box(a.bench_config(black_box(&config)));
            },
            || {
                black_box(b.bench_config(black_box(&config)));
            },
        );
    }
    both!("serial", 10000, |m| m::bench_serial(black_box(&config)));
    let packets: Vec<_> = before::build_command_packets(&config)
        .into_iter()
        .map(|mut p| {
            p[0] = 6;
            p
        })
        .collect();
    assert_eq!(assembled!(before, &packets), assembled!(after, &packets));
    both!("report6", 20000, |m| assembled!(m, black_box(&packets)));
    for (label, n) in [("sensor_cmd", 3), ("light_cmd", 218), ("config_cmd", 252)] {
        both!(label, 30000, |m| {
            let p = m::build_command_packets(black_box(&config[..n]));
            let q = black_box(&p).clone();
            black_box((&p[..], &q[..]));
        });
    }
    let lights: Vec<u8> = (0..=255).cycle().take(1350).collect();
    for (label, n) in [("lights16", 864), ("lights25", 1350)] {
        both!(label, 5000, |m| m::bench_pack(
            black_box(&lights[..n]),
            black_box([true, true])
        ));
    }
    let bytes = gif(23, 24, 8, 7);
    both!("animation_load", 100, |m| load!(m, black_box(&bytes)));
    both!("upload", 100, |m| m::prepare_upload(
        black_box(&bytes),
        0,
        m::LightsType::Released
    )
    .unwrap());
    let mut a = load!(before, &bytes);
    let mut b = load!(after, &bytes);
    compare(
        "playback",
        10000,
        || {
            black_box(&a.build_frame(black_box([341, 170]))[..]);
        },
        || {
            black_box(&b.build_frame(black_box([341, 170]))[..]);
        },
    );
}
