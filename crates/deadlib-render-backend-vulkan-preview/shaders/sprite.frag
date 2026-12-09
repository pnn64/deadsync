#version 450
layout(set=0,binding=0) uniform sampler2D atlas;
layout(location=0) in vec2 frag_uv;
layout(location=1) in vec4 frag_tint;
layout(location=0) out vec4 color;
void main(){ color=texture(atlas,frag_uv)*frag_tint; }
