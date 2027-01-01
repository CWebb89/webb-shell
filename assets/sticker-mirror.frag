#version 440
layout(location = 0) in vec2 uv;
layout(location = 1) in vec3 surface;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform material {
    mat4 qt_Matrix;
    float qt_Opacity;
    float passId;
    float peel;
    float elevation;
    vec2 sheetSize;
    vec2 axis;
    vec2 flex;
    vec2 inset;
    vec4 paper;
    vec4 ink;
    float focusAmount;
    float drawAmount;
    vec2 grip;
};
layout(binding = 1) uniform sampler2D source;
void main() {
    vec4 c = texture(source, uv);
    float light = cos(surface.x);
    if (light < 0.) c.rgb = mix(paper.rgb * c.a, c.rgb, .1);
    c.rgb *= .55 + .45 * abs(light);
    fragColor = c * qt_Opacity;
}
