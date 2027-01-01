#version 440
// In assets/: qsb --glsl "100 es,120,150" --qsbversion 64 -o peel.frag.qsb peel.frag
// Inspired by the subject-first and cellular transitions in pocket-dots.
// Draw over the desktop itself: no screenshot or second wallpaper texture.
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    float progress;
    float pixelScale;
    float seed;
    vec2 viewSize;
    vec4 crop;
    vec4 bounds;
    vec4 ink;
};
layout(binding = 1) uniform sampler2D source;
layout(binding = 2) uniform sampler2D field;

float noise(vec2 cell) {
    vec3 p = fract(vec3(cell.xyx) * vec3(0.1031, 0.1030, 0.0973) + seed);
    p += dot(p, p.yzx + 33.33);
    return fract((p.x + p.y) * p.z);
}

vec4 over(vec4 front, vec4 back) {
    return front + (1.0 - front.a) * back;
}

// Small clusters of cells, with one lit row on each advancing front.
vec4 bloom(vec2 pixel, vec4 image, bool subject) {
    vec2 cell = floor(pixel / 6.0);
    vec2 centre = (cell + 0.5) * 6.0;
    float arrival;
    float t;
    if (subject) {
        arrival = texture(field, (centre - crop.xy) / crop.zw).g;
        t = smoothstep(0.51, 0.98, progress);
    } else {
        vec2 uv = centre / viewSize;
        float a = distance(uv, vec2(0.22, 0.34));
        float b = distance(uv, vec2(0.78, 0.62)) + 0.10;
        float c = distance(uv, vec2(0.44, 0.86)) + 0.20;
        arrival = min(min(a, b), c) * 1.30;
        t = smoothstep(0.0, 0.98, progress);
    }
    arrival = 0.02 + 0.84 * arrival + 0.05 * noise(cell) + 0.03 * noise(floor(cell / 4.0));
    float age = t - arrival;
    float burn = (1.0 - smoothstep(0.0, 0.05, age)) * (subject ? 0.26 : 0.76);
    return mix(image, ink, burn) * smoothstep(-0.014, 0.006, age);
}

vec4 peel(vec2 pixel, vec4 image) {
    bool preview = progress < 0.0;
    float t = preview ? 0.48 : progress;
    float lift = smoothstep(0.19, 0.41, t) * (1.0 - smoothstep(0.49, 0.74, t));
    vec2 uv = (pixel - crop.xy) / crop.zw;
    vec2 centre = (bounds.xy + bounds.zw) * 0.5;
    // Tilt and lift just the cutout. The moving curl straightens as the
    // sticker meets the screen, leaving the final image perfectly registered.
    vec2 local = (uv - centre) * crop.zw;
    float turn = 0.038 * lift;
    mat2 tilt = mat2(cos(turn), sin(turn), -sin(turn), cos(turn));
    vec2 paper = centre + (tilt * local + vec2(0.0, lift * 12.0)) / ((1.0 + 0.035 * lift) * crop.zw);
    float height = (paper.y - bounds.y) / (bounds.w - bounds.y);
    float fold = height - (smoothstep(0.18, 0.49, t) * 1.4 - 0.18);
    paper.y += exp(-75.0 * fold * fold) * lift * 16.0 / crop.w;
    vec3 map = texture(field, paper).rgb;
    float dist = (map.r - 0.5) * 32.0 * pixelScale;
    float stroke = smoothstep(0.86, 0.99, 1.0 - abs(dist) / 16.0);
    float trace = smoothstep(height - 0.06, height + 0.02, smoothstep(0.015, 0.30, t) * 1.15 - 0.08);
    float fill = smoothstep(map.b - 0.06, map.b + 0.03, smoothstep(0.21, 0.47, t) * 1.16 - 0.10);
    float edge = smoothstep(-0.85, 0.85, dist);
    float border = smoothstep(-1.0, 1.0, dist + 5.0 * lift);
    float shade = (texture(field, paper - lift * vec2(5.0, 13.0) / crop.zw).r - 0.5) * 32.0 * pixelScale;
    vec4 base = preview ? vec4(image.rgb * 0.33, image.a) : bloom(pixel, image, true);
    if (!preview)
        base = over(base, vec4(0.0, 0.0, 0.0, 0.36 * smoothstep(0.0, 0.16, t)));
    base = over(vec4(0.0, 0.0, 0.0, 0.43 * lift * smoothstep(-14.0, 3.0, shade)), base);
    vec4 decal = texture(source, paper);
    decal = mix(decal, ink, 0.48 * lift * exp(-150.0 * fold * fold));
    vec4 rim = mix(ink, vec4(1.0), 0.65);
    vec4 cut = mix(rim, decal, edge) * border * fill;
    vec4 line = rim * stroke * trace * (1.0 - smoothstep(0.29, 0.47, t));
    return over(line, over(cut, base));
}

void main() {
    vec2 pixel = qt_TexCoord0 * viewSize;
    vec4 image = texture(source, (pixel - crop.xy) / crop.zw);
    bool subject = bounds.z > bounds.x;
    vec4 result = subject ? peel(pixel, image) : bloom(pixel, image, false);
    fragColor = qt_Opacity * mix(result, image, smoothstep(0.94, 1.0, progress));
}
