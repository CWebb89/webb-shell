#version 440
layout(location = 0) in vec4 qt_Vertex;
layout(location = 1) in vec2 qt_MultiTexCoord0;
layout(location = 0) out vec2 uv;
layout(location = 1) out vec3 surface;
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

void main() {
    uv = qt_MultiTexCoord0;
    vec2 p = qt_Vertex.xy - sheetSize * .5;
    vec2 tangent = vec2(-axis.y, axis.x);
    vec2 halfCut = sheetSize * .5 - inset;
    float span = max(1., dot(halfCut, abs(axis)));
    float across = dot(p, tangent) / max(1., dot(halfCut, abs(tangent)));
    // A crowned crease: tension travels faster down the centre than the edges.
    // The fold starts at the finger, not the far corner of the bounding box.
    float touched = clamp(dot(grip, axis), -span, span);
    float start = mix(span, max(touched, .16 * span), smoothstep(0., .25, peel));
    float travel = (start + .45 * span) * peel * (1. - .14 * across * across);
    float arc = max(0., dot(p, axis) - start + travel);
    float radius = clamp(span * .215, 9., 58.) * (1. + .25 * across);
    float angle = min(arc / radius, 2.67) * smoothstep(0., .22, peel);
    float tail = max(0., arc - radius * angle);
    float height = radius * (1. - cos(angle)) + tail * sin(angle);
    float back = arc - radius * sin(angle) - tail * cos(angle);
    vec2 pos = p - back * axis;
    // Lateral bow follows the hand after the adhesive releases.
    vec2 q = p / sheetSize;
    vec2 lever = (p - grip) / sheetSize;
    float lag = min(.88, dot(lever, lever)) * elevation;
    pos -= flex * lag;
    float rise = height + elevation * 19.;
    if (passId < .5)
        pos += vec2(.38, .70) * rise + vec2(1., 2.);
    else
        pos += (pos / max(sheetSize.x, sheetSize.y) * .21 - vec2(0., .16)) * rise;
    surface = vec3(angle, rise, dot(q, flex) * elevation / 100.);
    gl_Position = qt_Matrix * vec4(pos + sheetSize * .5, qt_Vertex.zw);
}
