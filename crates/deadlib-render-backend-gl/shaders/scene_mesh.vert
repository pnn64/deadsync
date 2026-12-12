#version 330 core
#if __VERSION__ == 120
attribute vec2 a_pos;
attribute vec4 a_color;
#else
layout (location = 0) in vec2 a_pos;
layout (location = 1) in vec4 a_color;

#endif
#if __VERSION__ == 120
varying vec4 v_color;
#else
out vec4 v_color;
#endif

uniform mat4 u_model_view_proj;

void main() {
    v_color = a_color;
    gl_Position = u_model_view_proj * vec4(a_pos, 0.0, 1.0);
}
