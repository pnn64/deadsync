#![cfg(windows)]
use deadlib_render_backend_directx_preview::{
    scene::{
        self as sc, Blend, DrawOp, Filter, FullSprite as Sprite, IDENTITY, OffscreenPass, Sampler,
        SceneConfig, SceneFrame, SceneRenderer, SpriteRun, TextureData, TextureRef, TextureUpdate,
    },
    *,
};
use std::time::{Duration, Instant};
fn texture(p: &[u8; 4]) -> TextureData<'_> {
    TextureData::Rgba {
        width: 1,
        height: 1,
        pixels: p,
    }
}
fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(2)
}
fn center(r: &mut SceneRenderer, f: &SceneFrame<'_>) -> [u8; 4] {
    assert!(matches!(
        r.draw(f, deadline(), true).unwrap(),
        FrameOutcome::Submitted(_)
    ));
    let (w, h) = r.extent();
    let b = r.take_capture().unwrap();
    let i = ((h / 2 * w + w / 2) * 4) as usize;
    b[i..i + 4].try_into().unwrap()
}
#[test]
#[ignore = "requires a real D3D11 device"]
fn real_scene_resource_lifetimes_and_forward_target() {
    let mut r = SceneRenderer::new_offscreen(SceneConfig {
        surface: Config {
            width: 48,
            height: 48,
            max_sprites: 8,
            max_feature_level: 0xa000,
            ..Default::default()
        },
        max_mesh_vertices: 4,
        max_textured_vertices: 4,
        max_textured_instances: 4,
        max_retained_geometries: 1,
        max_retained_bytes: 240,
        max_targets: 2,
        max_textures: 4,
        max_camera_matrices: 4,
        ..Default::default()
    })
    .unwrap();
    let red = [255, 0, 0, 255];
    let green = [0, 255, 0, 255];
    let blue = [0, 0, 255, 255];
    let black = [0, 0, 0, 255];
    let sampler = Sampler {
        filter: Filter::Nearest,
        ..Default::default()
    };
    let image = r.create_texture(texture(&red), sampler).unwrap();
    let stale = r.create_texture(texture(&blue), sampler).unwrap();
    r.delete_texture(stale).unwrap();
    let fresh = r.create_texture(texture(&blue), sampler).unwrap();
    assert_ne!(stale, fresh);
    assert!(r.delete_texture(stale).is_err());
    let sprites = [Sprite {
        center: [0., 0., 0., 1.],
        size: [2., 2.],
        rot_sin_cos: [0., 1.],
        tint: [1.; 4],
        uv_scale: [1.; 2],
        local_offset_rot_sin_cos: [0., 1.],
        ..Default::default()
    }];
    let sprite = |texture| {
        DrawOp::Sprite(SpriteRun {
            first: 0,
            count: 1,
            texture,
            blend: Blend::Alpha,
            camera: 0,
        })
    };
    let ops = [sprite(image.into())];
    let base = SceneFrame {
        clear_color: [0., 0., 0., 1.],
        projection: IDENTITY,
        cameras: &[],
        sprites: &sprites,
        mesh: &[],
        textured_vertices: &[],
        textured_instances: &[],
        targets: &[],
        ops: &ops,
        updates: &[],
    };
    assert_eq!(center(&mut r, &base), red);
    let updates = [
        TextureUpdate {
            texture: image,
            data: texture(&green),
        },
        TextureUpdate {
            texture: stale,
            data: texture(&blue),
        },
    ];
    assert!(
        r.draw(
            &SceneFrame {
                updates: &updates,
                ..base
            },
            deadline(),
            false
        )
        .is_err()
    );
    assert_eq!(center(&mut r, &base), red);
    r.resize(0, 0).unwrap();
    let pending = SceneFrame {
        updates: &updates[..1],
        ..base
    };
    assert!(matches!(
        r.draw(&pending, deadline(), false).unwrap(),
        FrameOutcome::Deferred {
            reason: DeferredReason::Suspended,
            ..
        }
    ));
    r.resize(32, 40).unwrap();
    assert_eq!(center(&mut r, &base), red);
    assert_eq!(center(&mut r, &pending), green);
    assert_eq!(center(&mut r, &base), green);
    r.retain_geometry(&[sc::TexturedVertex::default(); 3])
        .unwrap();
    assert!(
        r.retain_geometry(&[sc::TexturedVertex::default(); 3])
            .is_err()
    );
    let reference = |handle| TextureRef::Target {
        handle,
        nearest: true,
    };
    let main = [sprite(reference(1))];
    let a = [sprite(reference(2))];
    let b = [sprite(image.into())];
    let pass = |handle, ops| OffscreenPass {
        handle,
        width: 31,
        height: 27,
        viewport: [31, 27],
        float_color: false,
        alpha: true,
        depth: false,
        preserve: false,
        cameras: &[],
        ops,
    };
    let graph = [pass(1, &a), pass(2, &b)];
    let scene = SceneFrame {
        targets: &graph,
        ops: &main,
        ..base
    };
    assert_eq!(
        center(&mut r, &scene),
        black,
        "new forward target must sample defined zero"
    );
    assert_eq!(
        center(&mut r, &scene),
        green,
        "later target from previous committed frame"
    );
    let invalid = [sprite(reference(1))];
    let bad = [pass(1, &invalid), pass(2, &b)];
    assert!(
        r.draw(
            &SceneFrame {
                targets: &bad,
                updates: &updates[..1],
                ..scene
            },
            deadline(),
            false
        )
        .is_err()
    );
    assert_eq!(center(&mut r, &scene), green);
    assert!(matches!(
        r.draw(&base, deadline(), false).unwrap(),
        FrameOutcome::Submitted(_)
    ));
    // Grow all stores while at least one slot owns earlier submitted commands.
    // Resource replacement does not invalidate its query or the logical image IDs.
    r.reserve_frame(100, 100, 100, 100, 8, 513).unwrap();
    r.reserve_texture_slots(20).unwrap();
    let extra = r.create_texture(texture(&blue), sampler).unwrap();
    assert_eq!(center(&mut r, &base), green);
    r.delete_texture(extra).unwrap();
    assert!(matches!(
        r.draw(&base, deadline(), false).unwrap(),
        FrameOutcome::Submitted(_)
    ));
    r.delete_texture(image).unwrap(); // still-in-flight work retains backing resource
    assert!(r.draw(&base, deadline(), false).is_err());
    r.wait_idle().unwrap();
}

#[test]
#[ignore = "requires a real D3D11 device"]
fn real_scene_mips_camera_pages_and_yuv() {
    // Force the old runtime's small-buffer path as well as the automatically
    // selected constant-buffer range path. Camera 255 crosses a 64 KiB page.
    for cameras in [sc::CameraMode::Small, sc::CameraMode::Auto] {
        let mut r = SceneRenderer::new_offscreen(SceneConfig {
            surface: Config {
                width: 1,
                height: 1,
                max_sprites: 4,
                upload: UploadMode::NoOverwrite,
                ..Default::default()
            },
            cameras,
            max_camera_matrices: 257,
            ..Default::default()
        })
        .unwrap();
        let mut pixels = [0u8; 8 * 8 * 4];
        for y in 0..8 {
            for x in 0..8 {
                let p = (y * 8 + x) * 4;
                pixels[p + 3] = 255;
                if (3..5).contains(&x) && (3..5).contains(&y) {
                    pixels[p..p + 3].fill(255);
                }
            }
        }
        let rgba = |pixels| TextureData::Rgba {
            width: 8,
            height: 8,
            pixels,
        };
        let base_image = r.create_texture(rgba(&pixels), Sampler::default()).unwrap();
        let mipped = r
            .create_texture(
                rgba(&pixels),
                Sampler {
                    mipmaps: true,
                    ..Default::default()
                },
            )
            .unwrap();
        let yuv = |y| TextureData::Yuv420 {
            width: 2,
            height: 2,
            y,
            u: &[128],
            v: &[128],
            levels: [1., 0., 1., 0.],
            coeffs: [0.; 4],
        };
        let video = r.create_texture(yuv(&[64; 4]), Sampler::default()).unwrap();
        let sprites = [Sprite {
            center: [0., 0., 0., 1.],
            size: [2., 2.],
            rot_sin_cos: [0., 1.],
            tint: [1.; 4],
            uv_scale: [1.; 2],
            local_offset_rot_sin_cos: [0., 1.],
            ..Default::default()
        }];
        // Wrong cameras translate completely out of the viewport.
        let mut wrong = IDENTITY;
        wrong[12] = 4.;
        let mut matrices = [wrong; 256];
        matrices[255] = IDENTITY;
        let sprite = |id| {
            DrawOp::Sprite(SpriteRun {
                first: 0,
                count: 1,
                texture: TextureRef::Image(id),
                blend: Blend::Alpha,
                camera: 255,
            })
        };
        let ops = [sprite(mipped)];
        let f = SceneFrame {
            clear_color: [0., 0., 0., 0.],
            projection: wrong,
            cameras: &matrices,
            sprites: &sprites,
            mesh: &[],
            textured_vertices: &[],
            textured_instances: &[],
            targets: &[],
            ops: &ops,
            updates: &[],
        };
        let pixel = center(&mut r, &f);
        assert!(pixel[..3].iter().all(|&v| v.abs_diff(16) <= 1), "{pixel:?}");
        assert_eq!(pixel[3], 255);
        assert_eq!(
            center(
                &mut r,
                &SceneFrame {
                    ops: &[sprite(base_image)],
                    ..f
                }
            ),
            [255; 4]
        );
        let mut blue = [0u8; 8 * 8 * 4];
        for p in blue.as_chunks_mut::<4>().0 {
            p[2..].fill(255);
        }
        r.update_texture_now(TextureUpdate {
            texture: mipped,
            data: rgba(&blue),
        })
        .unwrap();
        assert_eq!(center(&mut r, &f), [0, 0, 255, 255]);
        let ops = [sprite(video)];
        let video_frame = SceneFrame { ops: &ops, ..f };
        assert_eq!(center(&mut r, &video_frame), [64, 64, 64, 255]);
        let updates = [TextureUpdate {
            texture: video,
            data: yuv(&[192; 4]),
        }];
        assert_eq!(
            center(
                &mut r,
                &SceneFrame {
                    updates: &updates,
                    ..video_frame
                }
            ),
            [192, 192, 192, 255]
        );
        assert_eq!(center(&mut r, &video_frame), [192, 192, 192, 255]);
        r.wait_idle().unwrap();
    }
}

#[test]
#[ignore = "requires a real D3D11 device"]
fn real_scene_retained_arena_append_preserves_existing_ranges() {
    let mut r = SceneRenderer::new_offscreen(SceneConfig {
        surface: Config {
            width: 32,
            height: 24,
            upload: UploadMode::NoOverwrite,
            max_feature_level: 0xa000,
            ..Default::default()
        },
        max_retained_bytes: 6 * size_of::<sc::TexturedVertex>(),
        max_retained_geometries: 2,
        ..Default::default()
    })
    .unwrap();
    let white = r
        .create_texture(texture(&[255; 4]), Sampler::default())
        .unwrap();
    let triangle = |color| {
        [[-1., -1., 0.], [3., -1., 0.], [-1., 3., 0.]].map(|pos| sc::TexturedVertex {
            pos,
            color,
            tex_matrix_scale: [1.; 2],
            ..Default::default()
        })
    };
    let model = [sc::TexturedInstance {
        model_col0: [1., 0., 0., 0.],
        model_col1: [0., 1., 0., 0.],
        model_col2: [0., 0., 1., 0.],
        model_col3: [0., 0., 0., 1.],
        tint: [1.; 4],
        uv_scale: [1.; 2],
        ..Default::default()
    }];
    let red = r.retain_geometry(&triangle([1., 0., 0., 1.])).unwrap();
    let run = |id| {
        DrawOp::Textured(sc::TexturedRun {
            first: 0,
            count: 1,
            geometry: sc::Geometry::Retained(id),
            texture: white.into(),
            additive: TextureRef::Missing,
            blend: Blend::Alpha,
            camera: 0,
            sampler: sc::MeshSampler::Texture,
            depth: sc::Depth::Off,
            clear_depth: false,
        })
    };
    let red_op = [run(red)];
    let f = SceneFrame {
        clear_color: [0., 0., 0., 1.],
        projection: IDENTITY,
        cameras: &[],
        sprites: &[],
        mesh: &[],
        textured_vertices: &[],
        textured_instances: &model,
        targets: &[],
        ops: &red_op,
        updates: &[],
    };
    // Red's arena range remains valid while the subsequent green range is
    // appended, including if the first slot's commands are still in flight.
    assert!(matches!(
        r.draw(&f, deadline(), false).unwrap(),
        FrameOutcome::Submitted(_)
    ));
    let green = r.retain_geometry(&triangle([0., 1., 0., 1.])).unwrap();
    assert!(r.retain_geometry(&triangle([0., 0., 1., 1.])).is_err());
    assert_eq!(
        center(
            &mut r,
            &SceneFrame {
                ops: &[run(green)],
                ..f
            }
        ),
        [0, 255, 0, 255]
    );
    assert_eq!(center(&mut r, &f), [255, 0, 0, 255]);
}
