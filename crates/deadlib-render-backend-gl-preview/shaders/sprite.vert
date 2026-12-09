#version 330 core
layout(location=0) in vec4 i_rect;
layout(location=1) in vec4 i_uv;
layout(location=2) in vec4 i_tint;
out vec2 v_uv;
flat out vec4 v_tint;
const vec2 corners[4] = vec2[4](vec2(-0.5,-0.5),vec2(0.5,-0.5),vec2(0.5,0.5),vec2(-0.5,0.5));
void main() {
    vec2 pos = corners[gl_VertexID];
    gl_Position = vec4(vec2(i_rect.x,-i_rect.y) + pos * i_rect.zw,0.0,1.0);
    v_uv = vec2(pos.x + 0.5,0.5 - pos.y) * (i_uv.zw-i_uv.xy) + i_uv.xy;
    v_tint = i_tint;
}
