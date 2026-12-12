#version 330 core
#if __VERSION__ == 120
varying vec4 v_color;
#else
in vec4 v_color;
#endif
#if __VERSION__ == 120
#define FragColor gl_FragColor
#else
out vec4 FragColor;
#endif

void main() {
    FragColor = v_color;
}
