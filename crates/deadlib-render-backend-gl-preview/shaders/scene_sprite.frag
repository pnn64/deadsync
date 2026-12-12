#version 330 core
#if __VERSION__ == 120
varying vec2 v_tex_coord;
varying vec2 v_quad;
varying vec4 v_tint;
varying vec4 v_edge_fade;
varying float v_texture_mask;
#else
in vec2 v_tex_coord;
in vec2 v_quad;
flat in vec4 v_tint;
flat in vec4 v_edge_fade;
flat in float v_texture_mask;
#endif
#if __VERSION__ == 120
#define FragColor gl_FragColor
#define SAMPLE texture2D
#else
out vec4 FragColor;
#define SAMPLE texture
#endif

uniform sampler2D u_texture;
uniform sampler2D u_texture_u;
uniform sampler2D u_texture_v;
uniform int u_yuv420;
uniform vec4 u_yuv_levels;
uniform vec4 u_yuv_coeffs;

vec4 sample_SAMPLE(vec2 uv) {
    if (u_yuv420 == 0) return SAMPLE(u_texture, uv);
    float y = SAMPLE(u_texture, uv).r * u_yuv_levels.x + u_yuv_levels.y;
    float u = SAMPLE(u_texture_u, uv).r * u_yuv_levels.z + u_yuv_levels.w;
    float v = SAMPLE(u_texture_v, uv).r * u_yuv_levels.z + u_yuv_levels.w;
    return vec4(
        y + u_yuv_coeffs.x * v,
        y + u_yuv_coeffs.y * u + u_yuv_coeffs.z * v,
        y + u_yuv_coeffs.w * u,
        1.0);
}

float edge_fade_factor(vec2 q, vec4 e) {
    float f = 1.0;
    if (e.x > 0.0) f = min(f, clamp(q.x / e.x, 0.0, 1.0));
    if (e.y > 0.0) f = min(f, clamp((1.0 - q.x) / e.y, 0.0, 1.0));
    if (e.z > 0.0) f = min(f, clamp(q.y / e.z, 0.0, 1.0));
    if (e.w > 0.0) f = min(f, clamp((1.0 - q.y) / e.w, 0.0, 1.0));
    return f;
}

void main() {
    vec4 s = sample_SAMPLE(v_tex_coord);
    float f = edge_fade_factor(v_quad, v_edge_fade);
    vec4 color = s * v_tint;
    if (v_texture_mask > 0.5) {
        color = vec4(v_tint.rgb, s.a * v_tint.a);
    }
    color.a *= f;
    FragColor = color;
}
