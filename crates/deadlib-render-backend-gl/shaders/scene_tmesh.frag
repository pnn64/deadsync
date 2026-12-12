#version 330 core
#if __VERSION__ == 120
varying vec2 v_uv;
varying vec4 v_color;
varying float v_texture_mask;
varying float v_cull_mode;
varying vec2 v_additive_uv;
varying float v_additive;
#else
in vec2 v_uv;
in vec4 v_color;
in float v_texture_mask;
in float v_cull_mode;
in vec2 v_additive_uv;
in float v_additive;
#endif
uniform sampler2D u_texture;
uniform sampler2D u_additive;
#if __VERSION__ == 120
#define out_color gl_FragColor
#define SAMPLE texture2D
#else
out vec4 out_color;
#define SAMPLE texture
#endif

void main() {
    if ((v_cull_mode > 0.5 && v_cull_mode < 1.5 && !gl_FrontFacing) || (v_cull_mode > 1.5 && gl_FrontFacing)) discard;
    vec4 texel = SAMPLE(u_texture, v_uv);
    vec4 color = texel * v_color;
    if (v_texture_mask > 0.5) {
        color = vec4(v_color.rgb, texel.a * v_color.a);
    } else if (v_additive > 0.5) {
        vec4 reflection = SAMPLE(u_additive, v_additive_uv);
        color = vec4(min(color.rgb + reflection.rgb, vec3(1.0)), color.a * reflection.a);
    }
    if (color.a <= 1.0 / 256.0) discard;
    out_color = color;
}
