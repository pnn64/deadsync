#![cfg(windows)]
use deadlib_render_backend_directx_preview::*;
use std::time::{Duration, Instant};
fn draw(r: &mut Renderer, s: &[Sprite]) -> Vec<u8> {
    assert!(matches!(
        r.draw(s, Instant::now() + Duration::from_secs(2), true)
            .unwrap(),
        FrameOutcome::Submitted(_)
    ));
    r.take_capture().unwrap()
}
fn px(b: &[u8], w: usize, x: usize, y: usize) -> [u8; 4] {
    b[(y * w + x) * 4..(y * w + x) * 4 + 4].try_into().unwrap()
}
#[test]
#[ignore = "requires a real Direct3D device"]
fn real_gpu_layout_upload_modes_and_lifetimes() {
    let atlas = [
        255, 255, 255, 255, 255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255,
    ];
    let a = Atlas {
        width: 2,
        height: 2,
        pixels: &atlas,
    };
    let full = Sprite {
        center: [0., 0.],
        size: [2., 2.],
        uv: [0., 0., 1., 1.],
        tint: [1.; 4],
    };
    let white = Sprite {
        uv: [0.1, 0.1, 0.4, 0.4],
        ..full
    };
    let red = Sprite {
        uv: [0.6, 0.1, 0.9, 0.4],
        size: [1., 1.],
        tint: [1., 1., 1., 0.5],
        ..full
    };
    let mut reference = None;
    for upload in [
        UploadMode::Discard,
        UploadMode::NoOverwrite,
        UploadMode::Update,
    ] {
        for geometry in [Geometry::Indexed, Geometry::Strip] {
            let mut r = Renderer::new_offscreen(
                Config {
                    width: 96,
                    height: 64,
                    max_sprites: 8,
                    slots: 3,
                    fence: FenceMode::EventQuery,
                    upload,
                    geometry,
                    gpu_timing: true,
                    max_feature_level: 0xa000,
                    ..Default::default()
                },
                &a,
            )
            .unwrap();
            assert_eq!(r.capabilities().feature_level, 0xa000);
            let empty = draw(&mut r, &[]);
            assert!(
                empty
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|p| *p == [0, 0, 0, 255])
            );
            let tiled = draw(&mut r, &[full]);
            assert_eq!(px(&tiled, 96, 24, 16), [255; 4]);
            assert_eq!(px(&tiled, 96, 72, 16), [255, 0, 0, 255]);
            assert_eq!(px(&tiled, 96, 24, 48), [0, 255, 0, 255]);
            assert_eq!(px(&tiled, 96, 72, 48), [0, 0, 255, 255]);
            let blended = draw(&mut r, &[white, red]);
            let c = px(&blended, 96, 48, 32);
            assert_eq!(c[0], 255);
            assert!((127..=128).contains(&c[1]) && (127..=128).contains(&c[2]));
            assert_eq!(c[3], 255);
            if let Some((ref t, ref b)) = reference {
                assert_eq!(t, &tiled);
                assert_eq!(b, &blended);
            } else {
                reference = Some((tiled.clone(), blended.clone()));
            }
            let mut timings = 0;
            for _ in 0..12 {
                let out = r
                    .draw(&[full], Instant::now() + Duration::from_secs(2), false)
                    .unwrap();
                if let FrameOutcome::Submitted(x) = out {
                    timings += usize::from(x.retired_gpu_ns.is_some());
                } else {
                    panic!("unexpected offscreen deferral");
                }
            }
            assert_eq!(draw(&mut r, &[full]), tiled);
            println!(
                "FL10.0 {:?}/{:?}, {} retired GPU samples",
                upload, geometry, timings
            );
            assert!(r.draw(&[full; 9], Instant::now(), false).is_err());
            r.resize(0, 0).unwrap();
            assert!(matches!(
                r.draw(&[full], Instant::now(), false).unwrap(),
                FrameOutcome::Deferred {
                    reason: DeferredReason::Suspended,
                    ..
                }
            ));
            r.resize(63, 37).unwrap();
            assert_eq!(draw(&mut r, &[full]).len(), 63 * 37 * 4);
            r.resize(96, 64).unwrap();
            assert_eq!(draw(&mut r, &[full]), tiled);
            r.wait_idle().unwrap();
        }
    }
}

#[test]
#[ignore = "requires a real Direct3D device"]
fn native_fence_matches_event_query_when_available() {
    let a = Atlas {
        width: 1,
        height: 1,
        pixels: &[255, 100, 30, 255],
    };
    let sprite = Sprite {
        center: [0., 0.],
        size: [2., 2.],
        uv: [0., 0., 1., 1.],
        tint: [1., 1., 1., 0.7],
    };
    let base = Config {
        width: 80,
        height: 48,
        max_sprites: 2,
        slots: 2,
        gpu_timing: true,
        ..Default::default()
    };
    let mut query = Renderer::new_offscreen(
        Config {
            fence: FenceMode::EventQuery,
            ..base
        },
        &a,
    )
    .unwrap();
    let expected = draw(&mut query, &[sprite]);
    let mut auto = Renderer::new_offscreen(
        Config {
            fence: FenceMode::Auto,
            ..base
        },
        &a,
    )
    .unwrap();
    println!("auto synchronization: {:?}", auto.capabilities().fence);
    for _ in 0..20 {
        assert!(
            auto.prepare_frame(Instant::now() + Duration::from_secs(2))
                .unwrap()
                .is_none()
        );
        assert_eq!(draw(&mut auto, &[sprite]), expected);
    }
    auto.wait_idle().unwrap();
}
