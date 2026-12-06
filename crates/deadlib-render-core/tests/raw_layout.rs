//! These records are uploaded directly by the renderer backends.
use deadlib_render_core::{
    CullMode, MeshVertex, SpriteInstanceRaw, TexturedMeshInstanceRaw, TexturedMeshVertex,
};
use std::mem::{offset_of, size_of};

#[test]
fn gpu_upload_records_keep_their_layout() {
    assert_eq!(size_of::<MeshVertex>(), 24);
    assert_eq!(offset_of!(MeshVertex, pos), 0);
    assert_eq!(offset_of!(MeshVertex, color), 8);

    assert_eq!(size_of::<TexturedMeshVertex>(), 60);
    assert_eq!(offset_of!(TexturedMeshVertex, normal), 0);
    assert_eq!(offset_of!(TexturedMeshVertex, pos), 16);
    assert_eq!(offset_of!(TexturedMeshVertex, uv), 28);
    assert_eq!(offset_of!(TexturedMeshVertex, color), 36);
    assert_eq!(offset_of!(TexturedMeshVertex, tex_matrix_scale), 52);

    assert_eq!(size_of::<SpriteInstanceRaw>(), 100);
    assert_eq!(offset_of!(SpriteInstanceRaw, center), 0);
    assert_eq!(offset_of!(SpriteInstanceRaw, size), 16);
    assert_eq!(offset_of!(SpriteInstanceRaw, rot_sin_cos), 24);
    assert_eq!(offset_of!(SpriteInstanceRaw, tint), 32);
    assert_eq!(offset_of!(SpriteInstanceRaw, uv_scale), 48);
    assert_eq!(offset_of!(SpriteInstanceRaw, uv_offset), 56);
    assert_eq!(offset_of!(SpriteInstanceRaw, local_offset), 64);
    assert_eq!(offset_of!(SpriteInstanceRaw, local_offset_rot_sin_cos), 72);
    assert_eq!(offset_of!(SpriteInstanceRaw, edge_fade), 80);
    assert_eq!(offset_of!(SpriteInstanceRaw, texture_mask), 96);

    assert_eq!(size_of::<TexturedMeshInstanceRaw>(), 184);
    assert_eq!(offset_of!(TexturedMeshInstanceRaw, model_col0), 0);
    assert_eq!(offset_of!(TexturedMeshInstanceRaw, model_col1), 16);
    assert_eq!(offset_of!(TexturedMeshInstanceRaw, model_col2), 32);
    assert_eq!(offset_of!(TexturedMeshInstanceRaw, model_col3), 48);
    assert_eq!(offset_of!(TexturedMeshInstanceRaw, tint), 64);
    assert_eq!(offset_of!(TexturedMeshInstanceRaw, uv_scale), 80);
    assert_eq!(offset_of!(TexturedMeshInstanceRaw, uv_offset), 88);
    assert_eq!(offset_of!(TexturedMeshInstanceRaw, uv_tex_shift), 96);
    assert_eq!(offset_of!(TexturedMeshInstanceRaw, texture_mask), 104);
    assert_eq!(offset_of!(TexturedMeshInstanceRaw, cull_mode), 108);
    assert_eq!(offset_of!(TexturedMeshInstanceRaw, sphere_rows), 112);
    assert_eq!(offset_of!(TexturedMeshInstanceRaw, additive_uv), 160);
    assert_eq!(offset_of!(TexturedMeshInstanceRaw, additive_texture), 176);
}

#[test]
fn raw_records_remain_pod_and_cull_values_match_shaders() {
    fn pod<T: bytemuck::Pod>() {}
    pod::<MeshVertex>();
    pod::<TexturedMeshVertex>();
    pod::<SpriteInstanceRaw>();
    pod::<TexturedMeshInstanceRaw>();
    assert_eq!(size_of::<CullMode>(), 1);
    assert_eq!(CullMode::default(), CullMode::None);
    assert_eq!(CullMode::None as u8, 0);
    assert_eq!(CullMode::Back as u8, 1);
    assert_eq!(CullMode::Front as u8, 2);
}
