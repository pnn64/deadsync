//! Vertex input layouts used by the Vulkan pipelines. These are the shared
//! C-layout upload records, not a second renderer.
use crate::vk;
use deadlib_render_core::{
    MeshVertex, SpriteInstanceRaw as InstanceData,
    TexturedMeshInstanceRaw as TexturedMeshInstanceGpu, TexturedMeshVertex,
};
use std::mem;

#[inline(always)]
pub(super) fn vertex_input_descriptions_textured_instanced() -> (
    [vk::VertexInputBindingDescription; 2],
    [vk::VertexInputAttributeDescription; 12],
) {
    // binding 0: unit quad [x,y,u,v]
    let b0 = vk::VertexInputBindingDescription::default()
        .binding(0)
        .stride(std::mem::size_of::<[f32; 4]>() as u32)
        .input_rate(vk::VertexInputRate::VERTEX);

    // binding 1: compact per-instance payload
    let b1 = vk::VertexInputBindingDescription::default()
        .binding(1)
        .stride(std::mem::size_of::<InstanceData>() as u32) // 88
        .input_rate(vk::VertexInputRate::INSTANCE);

    // per-vertex
    let a0 = vk::VertexInputAttributeDescription::default()
        .binding(0)
        .location(0)
        .format(vk::Format::R32G32_SFLOAT)
        .offset(0); // pos
    let a1 = vk::VertexInputAttributeDescription::default()
        .binding(0)
        .location(1)
        .format(vk::Format::R32G32_SFLOAT)
        .offset(8); // uv

    // per-instance
    let i_center = vk::VertexInputAttributeDescription::default()
        .binding(1)
        .location(2)
        .format(vk::Format::R32G32B32A32_SFLOAT)
        .offset(0);
    let i_size = vk::VertexInputAttributeDescription::default()
        .binding(1)
        .location(3)
        .format(vk::Format::R32G32_SFLOAT)
        .offset(16);
    let i_rot = vk::VertexInputAttributeDescription::default()
        .binding(1)
        .location(4)
        .format(vk::Format::R32G32_SFLOAT)
        .offset(24);
    let i_tint = vk::VertexInputAttributeDescription::default()
        .binding(1)
        .location(5)
        .format(vk::Format::R32G32B32A32_SFLOAT)
        .offset(32);
    let i_uvs = vk::VertexInputAttributeDescription::default()
        .binding(1)
        .location(6)
        .format(vk::Format::R32G32_SFLOAT)
        .offset(48);
    let i_uvo = vk::VertexInputAttributeDescription::default()
        .binding(1)
        .location(7)
        .format(vk::Format::R32G32_SFLOAT)
        .offset(56);
    let i_local_offset = vk::VertexInputAttributeDescription::default()
        .binding(1)
        .location(8)
        .format(vk::Format::R32G32_SFLOAT)
        .offset(64);
    let i_local_offset_rot = vk::VertexInputAttributeDescription::default()
        .binding(1)
        .location(9)
        .format(vk::Format::R32G32_SFLOAT)
        .offset(72);
    let i_fade = vk::VertexInputAttributeDescription::default()
        .binding(1)
        .location(10)
        .format(vk::Format::R32G32B32A32_SFLOAT)
        .offset(80);
    let i_texture_mask = vk::VertexInputAttributeDescription::default()
        .binding(1)
        .location(11)
        .format(vk::Format::R32_SFLOAT)
        .offset(96);

    (
        [b0, b1],
        [
            a0,
            a1,
            i_center,
            i_size,
            i_rot,
            i_tint,
            i_uvs,
            i_uvo,
            i_local_offset,
            i_local_offset_rot,
            i_fade,
            i_texture_mask,
        ],
    )
}

#[inline(always)]
pub(super) fn vertex_input_descriptions_mesh() -> (
    [vk::VertexInputBindingDescription; 1],
    [vk::VertexInputAttributeDescription; 2],
) {
    let b0 = vk::VertexInputBindingDescription::default()
        .binding(0)
        .stride(std::mem::size_of::<MeshVertex>() as u32)
        .input_rate(vk::VertexInputRate::VERTEX);

    let a_pos = vk::VertexInputAttributeDescription::default()
        .binding(0)
        .location(0)
        .format(vk::Format::R32G32_SFLOAT)
        .offset(0);
    let a_color = vk::VertexInputAttributeDescription::default()
        .binding(0)
        .location(1)
        .format(vk::Format::R32G32B32A32_SFLOAT)
        .offset(8);

    ([b0], [a_pos, a_color])
}

#[inline(always)]
pub(super) fn textured_mesh_vertex_input() -> (
    [vk::VertexInputBindingDescription; 2],
    [vk::VertexInputAttributeDescription; 16],
) {
    let bindings = [
        vk::VertexInputBindingDescription::default()
            .binding(0)
            .stride(mem::size_of::<TexturedMeshVertex>() as u32)
            .input_rate(vk::VertexInputRate::VERTEX),
        vk::VertexInputBindingDescription::default()
            .binding(1)
            .stride(mem::size_of::<TexturedMeshInstanceGpu>() as u32)
            .input_rate(vk::VertexInputRate::INSTANCE),
    ];
    let attributes = std::array::from_fn(|location| {
        let (binding, offset, format) = match location {
            0 => (0, 16, vk::Format::R32G32B32_SFLOAT),
            1 => (0, 28, vk::Format::R32G32_SFLOAT),
            2 => (0, 36, vk::Format::R32G32B32A32_SFLOAT),
            3 => (0, 52, vk::Format::R32G32_SFLOAT),
            4 => (0, 0, vk::Format::R32G32B32A32_SFLOAT),
            _ => (
                1,
                (location as u32 - 5) * 16,
                vk::Format::R32G32B32A32_SFLOAT,
            ),
        };
        vk::VertexInputAttributeDescription::default()
            .location(location as u32)
            .binding(binding)
            .offset(offset)
            .format(format)
    });
    (bindings, attributes)
}
