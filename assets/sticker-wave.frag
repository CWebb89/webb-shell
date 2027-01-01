#version 440
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    vec4 ink;
    float radius;
    vec2 center;
    vec2 dims;
};
layout(binding = 1) uniform sampler2D source;
void main() {
    float swept = smoothstep(0., 42., radius-distance(qt_TexCoord0*dims, center));
    float rim = smoothstep(.22, .82, texture(source, qt_TexCoord0).r);
    fragColor = ink * (qt_Opacity * swept * rim * .74);
}
