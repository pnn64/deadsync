#![cfg(target_os = "macos")]
use deadlib_render_backend_metal_preview::{
    scene::{
        self as sc, DrawOp, OffscreenPass, Sampler, SceneConfig, SceneFrame, SceneRenderer,
        SpriteRun, TextureData, TextureRef, TextureUpdate,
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
    let (w, h, b) = r.take_capture().unwrap();
    let i = ((h / 2 * w + w / 2) * 4) as usize;
    b[i..i + 4].try_into().unwrap()
}
#[test]
#[ignore = "requires a real macOS Metal device"]
fn real_scene_resource_lifetimes_and_forward_target() {
    let mut r = SceneRenderer::new_offscreen(SceneConfig {
        surface: Config {
            width: 48,
            height: 48,
            max_sprites: 8,
            ..Default::default()
        },
        max_mesh_vertices: 4,
        adaptive_geometry: true,
        max_textured_vertices: 4,
        max_textured_instances: 4,
        max_retained_geometries: 1,
        max_retained_bytes: 240,
        max_targets: 2,
        max_textures: 4,
        max_upload_bytes: 1024,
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
    r.delete_texture(image).unwrap(); // still-in-flight work retains backing resource
    assert!(r.draw(&base, deadline(), false).is_err());
    r.wait_idle().unwrap();
}

#[test]
#[ignore = "requires a real macOS Metal device"]
fn facade_queued_updates_and_growth() {
    let mut r = SceneRenderer::new_offscreen(SceneConfig {
        surface: Config {
            width: 32,
            height: 32,
            max_sprites: 1,
            ..Default::default()
        },
        max_textures: 1,
        max_mesh_vertices: 1,
        max_textured_vertices: 1,
        max_textured_instances: 1,
        max_upload_bytes: 16,
        ..Default::default()
    })
    .unwrap();
    let red = [255, 0, 0, 255];
    let green = [0, 255, 0, 255];
    let blue = [0, 0, 255, 255];
    let sampler = Sampler {
        filter: Filter::Nearest,
        ..Default::default()
    };
    let id = r.create_texture_deferred(texture(&red), sampler).unwrap();
    assert!(r.create_texture_deferred(texture(&blue), sampler).is_err());
    r.reserve_texture_slots(1).unwrap();
    let unused = r.create_texture_deferred(texture(&blue), sampler).unwrap();
    r.delete_texture(unused).unwrap();
    let replacement = r.create_texture_deferred(texture(&red), sampler).unwrap();
    assert_ne!(unused, replacement);
    assert!(
        r.queue_texture_update(TextureUpdate {
            texture: unused,
            data: texture(&blue)
        })
        .is_err()
    );
    let sprite = Sprite {
        center: [0., 0., 0., 1.],
        size: [2., 2.],
        rot_sin_cos: [0., 1.],
        tint: [1.; 4],
        uv_scale: [1.; 2],
        local_offset_rot_sin_cos: [0., 1.],
        ..Default::default()
    };
    let sprites = [sprite; 3];
    let ops = [DrawOp::Sprite(SpriteRun {
        first: 0,
        count: 3,
        texture: id.into(),
        blend: Blend::Alpha,
        camera: 0,
    })];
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
    assert!(r.draw(&base, deadline(), false).is_err());
    // Growing streams cannot consume an invalid or suspended frame's upload.
    r.reserve_frame(3, 8, 8, 8, 128).unwrap();
    assert_eq!(center(&mut r, &base), red);
    for pixels in [&green, &blue] {
        r.queue_texture_update(TextureUpdate {
            texture: id,
            data: texture(pixels),
        })
        .unwrap();
    }
    let invalid = SceneFrame {
        sprites: &[],
        ..base
    };
    assert!(r.draw(&invalid, deadline(), false).is_err());
    assert_eq!(center(&mut r, &base), blue);
    // Reuse all pending-staging slots, including commands not synchronously captured.
    for _ in 0..5 {
        r.queue_texture_update(TextureUpdate {
            texture: id,
            data: texture(&green),
        })
        .unwrap();
        assert!(
            matches!(r.draw(&base, deadline(), false).unwrap(), FrameOutcome::Submitted(report) if report.vertices == 12)
        );
    }
    assert_eq!(center(&mut r, &base), green);
    r.resize(0, 0).unwrap();
    r.queue_texture_update(TextureUpdate {
        texture: id,
        data: texture(&red),
    })
    .unwrap();
    assert!(matches!(
        r.draw(&base, deadline(), false).unwrap(),
        FrameOutcome::Deferred {
            reason: DeferredReason::Suspended,
            ..
        }
    ));
    r.resize(32, 32).unwrap();
    assert_eq!(center(&mut r, &base), red);
    r.wait_idle().unwrap();
    assert_eq!(r.completed_serial(), r.submitted_serial());
}
