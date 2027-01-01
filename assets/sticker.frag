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
layout(binding = 1) uniform sampler2D artwork;
layout(binding = 2) uniform sampler2D coverage;

void main() {
    float a = surface.x;
    bool reverseSide = a > 1.570796;
    vec3 halos = texture(coverage, uv).rgb;
    if (passId < .5) {
        float penumbra = mix(halos.r, halos.g, smoothstep(0., 36., surface.y));
        float shade = (.40 - .16 * smoothstep(0., 80., surface.y)) * penumbra;
        fragColor = vec4(0., 0., 0., shade * qt_Opacity);
        return;
    }
    if (reverseSide != (passId > 1.5)) discard;
    vec4 src = texture(artwork, uv);
    float reached = smoothstep(halos.b - .035, halos.b, drawAmount);
    float vinyl = max(src.a, smoothstep(.055, .12, halos.r) * mix(1., reached, focusAmount));
    vec3 base = mix(paper.rgb, ink.rgb, focusAmount);
    vec3 paint = src.rgb + base * (1. - src.a);
    // Grazing light makes both sides meet in a dark line at the turning point.
    float light = .53 + .47 * abs(cos(a));
    float sheen = exp(-64. * (a - .74) * (a - .74));
    if (reverseSide) {
        paint = mix(paper.rgb, paint, .09);
        sheen = exp(-24. * (a - 2.18) * (a - 2.18));
    }
    paint = paint * (light + surface.z) + vec3(.22 * sheen);
    fragColor = vec4(clamp(paint, 0., 1.) * vinyl, vinyl) * qt_Opacity;
}
