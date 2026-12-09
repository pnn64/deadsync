#version 330 core
in vec2 v_uv;
flat in vec4 v_tint;
out vec4 color;
uniform sampler2D u_atlas;
void main() { color = texture(u_atlas,v_uv) * v_tint; }
