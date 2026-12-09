#version 450
layout(location=0) in vec2 center;
layout(location=1) in vec2 size;
layout(location=2) in vec4 uv_rect;
layout(location=3) in vec4 tint;
layout(location=0) out vec2 frag_uv;
layout(location=1) out vec4 frag_tint;
const vec2 corners[6]=vec2[6](
    vec2(0.0,0.0),vec2(1.0,0.0),vec2(0.0,1.0),
    vec2(0.0,1.0),vec2(1.0,0.0),vec2(1.0,1.0)
);
void main(){
    vec2 corner=corners[gl_VertexIndex];
    gl_Position=vec4(center+(corner-0.5)*size,0.0,1.0);
    frag_uv=mix(uv_rect.xy,uv_rect.zw,corner);
    frag_tint=tint;
}
