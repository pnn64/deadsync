#include <metal_stdlib>
using namespace metal;

struct SpriteInstance {
    packed_float4 center;
    packed_float2 size;
    packed_float2 rot_sin_cos;
    packed_float4 tint;
    packed_float2 uv_scale;
    packed_float2 uv_offset;
    packed_float2 local_offset;
    packed_float2 local_offset_rot_sin_cos;
    packed_float4 edge_fade;
    float texture_mask;
};

struct SpriteOut {
    float4 pos [[position]];
    float2 uv;
    float2 quad_uv;
    float4 tint;
    float4 edge_fade;
    float texture_mask;
};

vertex SpriteOut sprite_native_vertex(
    uint vertex_id [[vertex_id]],
    uint instance_id [[instance_id]],
    const device SpriteInstance *instances [[buffer(0)]],
    constant float4x4 &proj [[buffer(1)]])
{
    constexpr float2 positions[6] = {
        float2(-0.5, -0.5), float2(0.5, -0.5), float2(0.5, 0.5),
        float2(0.5, 0.5), float2(-0.5, 0.5), float2(-0.5, -0.5),
    };
    constexpr float2 uvs[6] = {
        float2(0.0, 1.0), float2(1.0, 1.0), float2(1.0, 0.0),
        float2(1.0, 0.0), float2(0.0, 0.0), float2(0.0, 1.0),
    };
    SpriteInstance inst = instances[instance_id];
    float2 size = float2(inst.size);
    float2 rot = float2(inst.rot_sin_cos);
    float2 local = positions[vertex_id] * size;
    float2 rotated = float2(
        rot.y * local.x - rot.x * local.y,
        rot.x * local.x + rot.y * local.y);
    float2 offset = float2(inst.local_offset);
    float2 offset_rot = float2(inst.local_offset_rot_sin_cos);
    float2 offset_world = float2(
        offset_rot.y * offset.x - offset_rot.x * offset.y,
        offset_rot.x * offset.x + offset_rot.y * offset.y);
    float4 center = float4(inst.center);

    SpriteOut out;
    out.pos = proj * float4(center.xy + rotated + offset_world, center.z, 1.0);
    // Engine cameras use [-w, w] depth; Metal clips to [0, w].
    out.pos.z = (out.pos.z + out.pos.w) * 0.5;
    out.uv = uvs[vertex_id] * float2(inst.uv_scale) + float2(inst.uv_offset);
    out.quad_uv = uvs[vertex_id];
    out.tint = float4(inst.tint);
    out.edge_fade = float4(inst.edge_fade);
    out.texture_mask = inst.texture_mask;
    return out;
}

vertex SpriteOut sprite_indexed_vertex(
    uint vertex_id [[vertex_id]],
    uint instance_id [[instance_id]],
    const device SpriteInstance *instances [[buffer(0)]],
    constant float4x4 &proj [[buffer(1)]])
{
    constexpr float2 positions[4] = {
        float2(-0.5, -0.5), float2(0.5, -0.5), float2(0.5, 0.5),
        float2(-0.5, 0.5),
    };
    constexpr float2 uvs[4] = {
        float2(0.0, 1.0), float2(1.0, 1.0), float2(1.0, 0.0),
        float2(0.0, 0.0),
    };
    SpriteInstance inst = instances[instance_id];
    float2 size = float2(inst.size);
    float2 rot = float2(inst.rot_sin_cos);
    float2 local = positions[vertex_id] * size;
    float2 rotated = float2(
        rot.y * local.x - rot.x * local.y,
        rot.x * local.x + rot.y * local.y);
    float2 offset = float2(inst.local_offset);
    float2 offset_rot = float2(inst.local_offset_rot_sin_cos);
    float2 offset_world = float2(
        offset_rot.y * offset.x - offset_rot.x * offset.y,
        offset_rot.x * offset.x + offset_rot.y * offset.y);
    float4 center = float4(inst.center);

    SpriteOut out;
    out.pos = proj * float4(center.xy + rotated + offset_world, center.z, 1.0);
    // Engine cameras use [-w, w] depth; Metal clips to [0, w].
    out.pos.z = (out.pos.z + out.pos.w) * 0.5;
    out.uv = uvs[vertex_id] * float2(inst.uv_scale) + float2(inst.uv_offset);
    out.quad_uv = uvs[vertex_id];
    out.tint = float4(inst.tint);
    out.edge_fade = float4(inst.edge_fade);
    out.texture_mask = inst.texture_mask;
    return out;
}

static float edge_factor(float t, float feather_l, float feather_r)
{
    float l = feather_l > 0.0 ? clamp(t / feather_l, 0.0, 1.0) : 1.0;
    float r = feather_r > 0.0 ? clamp((1.0 - t) / feather_r, 0.0, 1.0) : 1.0;
    return min(l, r);
}

fragment float4 sprite_fragment(
    SpriteOut in [[stage_in]],
    texture2d<float> tex [[texture(0)]],
    sampler tex_sampler [[sampler(0)]])
{
    float4 texel = tex.sample(tex_sampler, in.uv);
    float fade_x = edge_factor(in.quad_uv.x, in.edge_fade.x, in.edge_fade.y);
    float fade_y = edge_factor(in.quad_uv.y, in.edge_fade.z, in.edge_fade.w);
    float4 color = texel * in.tint;
    if (in.texture_mask > 0.5) {
        color = float4(in.tint.rgb, texel.a * in.tint.a);
    }
    color.a *= min(fade_x, fade_y);
    return color;
}
