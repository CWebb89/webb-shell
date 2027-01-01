#version 440
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    vec4 backing;
    vec2 dims;
};
layout(binding = 1) uniform sampler2D source;
void main() {
    vec2 uv = qt_TexCoord0;
    vec2 bevel = vec2(3., 5.) / dims;
    float light = texture(source, uv - bevel).a;
    vec3 tint = backing.rgb * (.64 + .36 * light);
    fragColor = vec4(tint, 1.) * (qt_Opacity * texture(source, uv).a);
}
