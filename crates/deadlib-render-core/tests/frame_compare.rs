use deadlib_render_core::{
    BlendMode, DrawOp, MeshRun, MeshVertex, RenderFrame, SpriteInstanceRaw, SpriteRun,
    TexturedMeshGeometry, TexturedMeshInstanceRaw, TexturedMeshRun, TexturedMeshVertex,
    TexturedMeshVertices,
    frame_compare::{FrameMismatch, compare_render_frames, compare_render_frames_semantic},
};
use deadlib_math::Mat4;
use std::sync::Arc;

fn render_fixture() -> RenderFrame {
    let geometry: Arc<[TexturedMeshVertex]> = Arc::from([TexturedMeshVertex::default(); 3]);
    RenderFrame {
        clear_color: [0.1, 0.2, 0.3, 1.0],
        render_targets: Vec::new(),
        cameras: vec![Mat4::IDENTITY],
        sprite_instances: vec![sprite_instance()],
        mesh_vertices: vec![MeshVertex::default(); 3],
        tmesh_instances: vec![TexturedMeshInstanceRaw::new(
            Mat4::IDENTITY,
            [1.0; 4],
            [1.0; 2],
            [0.0; 2],
            [0.0; 2],
            false,
        )],
        tmesh_geometries: vec![TexturedMeshGeometry {
            vertices: TexturedMeshVertices::Shared(geometry),
            cache_key: 41,
        }],
        ops: vec![
            DrawOp::Sprite(SpriteRun {
                instance_start: 0,
                instance_count: 1,
                blend: BlendMode::Alpha,
                texture_handle: 7,
                camera: 0,
            }),
            DrawOp::Mesh(MeshRun {
                vertex_start: 0,
                vertex_count: 3,
                blend: BlendMode::Add,
                camera: 0,
            }),
            DrawOp::TexturedMesh(TexturedMeshRun {
                sampler: None,
                additive_texture: 0,
                geometry: 0,
                instance_start: 0,
                instance_count: 1,
                blend: BlendMode::Alpha,
                texture_handle: 8,
                camera: 0,
                depth_test: true,
                depth_write: true,
                depth_test_on_fail: false,
                clear_depth: false,
            }),
        ],
    }
}

const fn sprite_instance() -> SpriteInstanceRaw {
    SpriteInstanceRaw {
        center: [0.0, 0.0, 0.0, 1.0],
        size: [1.0, 1.0],
        rot_sin_cos: [0.0, 1.0],
        tint: [1.0; 4],
        uv_scale: [1.0; 2],
        uv_offset: [0.0; 2],
        local_offset: [0.0; 2],
        local_offset_rot_sin_cos: [0.0, 1.0],
        edge_fade: [0.0; 4],
        texture_mask: 0.0,
    }
}

#[test]
fn cloned_frame_matches() {
    let expected = render_fixture();
    let actual = expected.clone();
    assert_eq!(compare_render_frames(&expected, &actual), Ok(()));
}

#[test]
fn model_sampler_changes_are_compared() {
    let expected = render_fixture();
    let mut actual = expected.clone();
    let run = actual
        .ops
        .iter_mut()
        .find_map(|op| {
            if let DrawOp::TexturedMesh(run) = op {
                Some(run)
            } else {
                None
            }
        })
        .expect("fixture contains a Model draw");
    run.sampler = Some(deadlib_render_core::MeshSampler::Override {
        filter: deadlib_render_core::SamplerFilter::Nearest,
        wrap: deadlib_render_core::SamplerWrap::Clamp,
    });
    assert!(compare_render_frames(&expected, &actual).is_err());
    assert!(compare_render_frames_semantic(&expected, &actual).is_err());
}

#[test]
fn clear_color_difference_is_reported() {
    let expected = render_fixture();
    let mut actual = expected.clone();
    actual.clear_color[1] = 0.25;
    assert_eq!(
        compare_render_frames(&expected, &actual),
        Err(FrameMismatch {
            section: "frame",
            index: 0,
            field: "clear_color",
        })
    );
}

#[test]
fn retained_geometry_identity_is_compared() {
    let expected = render_fixture();
    let mut actual = expected.clone();
    let copied: Arc<[TexturedMeshVertex]> = Arc::from(actual.tmesh_geometries[0].vertices.as_ref());
    actual.tmesh_geometries[0].vertices = TexturedMeshVertices::Shared(copied);
    assert_eq!(
        compare_render_frames(&expected, &actual),
        Err(FrameMismatch {
            section: "tmesh_geometry",
            index: 0,
            field: "identity",
        })
    );
}

#[test]
fn semantic_comparison_ignores_retained_geometry_allocation_identity() {
    let expected = render_fixture();
    let mut actual = expected.clone();
    let copied: Arc<[TexturedMeshVertex]> = Arc::from(actual.tmesh_geometries[0].vertices.as_ref());
    actual.tmesh_geometries[0].vertices = TexturedMeshVertices::Shared(copied);

    assert_eq!(compare_render_frames_semantic(&expected, &actual), Ok(()));
}

#[test]
fn draw_operation_state_is_compared() {
    let expected = render_fixture();
    let mut actual = expected.clone();
    let DrawOp::Sprite(run) = &mut actual.ops[0] else {
        panic!("fixture starts with a sprite operation");
    };
    run.blend = BlendMode::Add;
    assert_eq!(
        compare_render_frames(&expected, &actual),
        Err(FrameMismatch {
            section: "draw_op",
            index: 0,
            field: "value",
        })
    );
}

#[test]
fn semantic_comparison_accepts_equivalent_sprite_run_coalescing() {
    let mut expected = render_fixture();
    expected.sprite_instances.push(SpriteInstanceRaw {
        center: [2.0, 3.0, 0.0, 1.0],
        ..sprite_instance()
    });
    expected.ops.insert(
        1,
        DrawOp::Sprite(SpriteRun {
            instance_start: 1,
            instance_count: 1,
            blend: BlendMode::Alpha,
            texture_handle: 7,
            camera: 0,
        }),
    );
    let mut actual = expected.clone();
    actual.ops.remove(1);
    let DrawOp::Sprite(run) = &mut actual.ops[0] else {
        panic!("fixture starts with a sprite operation");
    };
    run.instance_count = 2;

    assert_ne!(compare_render_frames(&expected, &actual), Ok(()));
    assert_eq!(compare_render_frames_semantic(&expected, &actual), Ok(()));
}

#[test]
fn semantic_comparison_accepts_mesh_and_textured_mesh_coalescing() {
    let mut split = render_fixture();
    split.mesh_vertices.extend(
        [MeshVertex {
            pos: [0.25, 0.5],
            color: [0.5; 4],
        }; 3],
    );
    split.ops.insert(
        2,
        DrawOp::Mesh(MeshRun {
            vertex_start: 3,
            vertex_count: 3,
            blend: BlendMode::Add,
            camera: 0,
        }),
    );
    split.tmesh_instances.push(TexturedMeshInstanceRaw::new(
        Mat4::from_rotation_z(0.25),
        [0.5; 4],
        [1.0; 2],
        [0.0; 2],
        [0.0; 2],
        true,
    ));
    split.ops.push(DrawOp::TexturedMesh(TexturedMeshRun {
        sampler: None,
        additive_texture: 0,
        geometry: 0,
        instance_start: 1,
        instance_count: 1,
        blend: BlendMode::Alpha,
        texture_handle: 8,
        camera: 0,
        depth_test: true,
        depth_write: true,
        depth_test_on_fail: false,
        clear_depth: false,
    }));
    let mut joined = split.clone();
    let DrawOp::Mesh(run) = &mut joined.ops[1] else {
        unreachable!()
    };
    run.vertex_count = 6;
    joined.ops.remove(2);
    let DrawOp::TexturedMesh(run) = &mut joined.ops[2] else {
        unreachable!()
    };
    run.instance_count = 2;
    joined.ops.pop();
    assert_eq!(compare_render_frames_semantic(&split, &joined), Ok(()));
    let mut wrong = joined.clone();
    wrong.mesh_vertices.swap(0, 3);
    assert!(compare_render_frames_semantic(&split, &wrong).is_err());
    let mut wrong = joined.clone();
    wrong.tmesh_instances.swap(0, 1);
    assert!(compare_render_frames_semantic(&split, &wrong).is_err());

    let target_frame = |frame: RenderFrame| {
        let mut outer = render_fixture();
        outer
            .render_targets
            .push(deadlib_render_core::RenderTargetFrame {
                texture_handle: deadlib_render_core::render_target_texture_handle(1),
                width: 64,
                height: 64,
                viewport: [64, 64],
                float_color: false,
                alpha: true,
                depth: true,
                preserve: false,
                cameras: frame.cameras,
                sprite_instances: frame.sprite_instances,
                mesh_vertices: frame.mesh_vertices,
                tmesh_instances: frame.tmesh_instances,
                tmesh_geometries: frame.tmesh_geometries,
                ops: frame.ops,
            });
        outer
    };
    let expected = target_frame(split);
    let mut actual = target_frame(joined);
    assert_eq!(compare_render_frames_semantic(&expected, &actual), Ok(()));
    actual.render_targets[0].viewport[0] = 32;
    let mismatch = compare_render_frames_semantic(&expected, &actual).unwrap_err();
    assert_eq!(mismatch.field, "viewport");
    actual.render_targets[0].viewport = [64, 64];
    actual.render_targets[0].float_color = true;
    let mismatch = compare_render_frames_semantic(&expected, &actual).unwrap_err();
    assert_eq!(mismatch.field, "float_color");
    actual.render_targets[0].float_color = false;
    actual.render_targets[0].depth = false;
    assert!(compare_render_frames_semantic(&expected, &actual).is_err());
}
