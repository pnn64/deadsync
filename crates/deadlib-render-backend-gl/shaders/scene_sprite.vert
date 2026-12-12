#version 330 core
#if __VERSION__ == 120
attribute vec2 a_corner;
uniform vec4 u_instance[7];
#define i_center u_instance[0]
#define size_rot u_instance[1]
#define i_tint u_instance[2]
#define uv_transform u_instance[3]
#define offset_rot u_instance[4]
#define i_edge_fade u_instance[5]
#define i_texture_mask u_instance[6].x
#else
layout(location=0) in vec4 i_center;
layout(location=1) in vec4 size_rot;
layout(location=2) in vec4 i_tint;
layout(location=3) in vec4 uv_transform;
layout(location=4) in vec4 offset_rot;
layout(location=5) in vec4 i_edge_fade;
layout(location=6) in float i_texture_mask;
const vec2 positions[4]=vec2[4](vec2(-0.5,-0.5),vec2(0.5,-0.5),vec2(0.5,0.5),vec2(-0.5,0.5));
const vec2 texcoords[4]=vec2[4](vec2(0,1),vec2(1,1),vec2(1,0),vec2(0,0));
#endif
#if __VERSION__ == 120
varying vec2 v_tex_coord;
varying vec2 v_quad; // a_tex_coord in quad space [0..1], unaffected by uv scale/offset
varying vec4 v_tint;
varying vec4 v_edge_fade;
varying float v_texture_mask;
#else
out vec2 v_tex_coord;
out vec2 v_quad; // a_tex_coord in quad space [0..1], unaffected by uv scale/offset
flat out vec4 v_tint;
flat out vec4 v_edge_fade;
flat out float v_texture_mask;
#endif

uniform mat4 u_model_view_proj;

void main() {
#if __VERSION__ == 120
    vec2 a_pos = a_corner;
    vec2 a_tex_coord = vec2(a_corner.x + 0.5, 0.5 - a_corner.y);
#else
    vec2 a_pos=positions[gl_VertexID];
    vec2 a_tex_coord=texcoords[gl_VertexID];
#endif
    vec2 i_size=size_rot.xy;
    vec2 i_rot_sin_cos=size_rot.zw;
    vec2 i_uv_scale=uv_transform.xy;
    vec2 i_uv_offset=uv_transform.zw;
    vec2 i_local_offset=offset_rot.xy;
    vec2 i_local_offset_rot_sin_cos=offset_rot.zw;
    v_quad = a_tex_coord;

    vec2 local = vec2(a_pos.x * i_size.x, a_pos.y * i_size.y);
    float s = i_rot_sin_cos.x;
    float c = i_rot_sin_cos.y;
    vec2 rotated = vec2(
        c * local.x - s * local.y,
        s * local.x + c * local.y
    );

    float so = i_local_offset_rot_sin_cos.x;
    float co = i_local_offset_rot_sin_cos.y;
    vec2 local_offset_world = vec2(
        co * i_local_offset.x - so * i_local_offset.y,
        so * i_local_offset.x + co * i_local_offset.y
    );

    vec3 world = vec3(i_center.xy + rotated + local_offset_world, i_center.z);
    gl_Position = u_model_view_proj * vec4(world, 1.0);
    v_tex_coord = a_tex_coord * i_uv_scale + i_uv_offset;
    v_tint = i_tint;
    v_edge_fade = i_edge_fade;
    v_texture_mask = i_texture_mask;
}
