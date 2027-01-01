#version 440
// The live desktop is behind this transparent surface. No screen texture,
// capture permission, old-image reload or second video player is required.
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    float progress;
    float outlineMode;
    float seed;
    float pixelScale;
    vec2 viewSize;
    vec4 crop;
    vec4 ember;
    vec4 ink;
    float prelude;
};
layout(binding = 1) uniform sampler2D source;
layout(binding = 2) uniform sampler2D field;
layout(binding = 3) uniform sampler2D route;

vec2 sampleAt(vec2 p) {
    return (p - crop.xy) / crop.zw;
}

float unpackRank(vec2 pair) {
    return dot(pair, vec2(256., 1.)) / 257.;
}

vec4 colonies(vec2 p, vec2 centre) {
    // Pocket-style Automatic grows larger tiles with an image-coloured
    // leading edge. Explicit Bloom keeps the fine, sparkling colonies.
    bool automatic = outlineMode < -.5;
    float pitch = automatic ? 8. : 4.;
    vec2 cell = floor(p / pitch);
    vec2 uv = (cell + .5) / ceil(viewSize / pitch);
    if (seed > .5) uv.x = 1. - uv.x;
    if (fract(2. * seed) > .5) uv.y = 1. - uv.y;
    vec3 timing = texture(field, uv).rgb;
    // Preserve the pixel grid even on outputs larger than the baked
    // field. A cold pick takes its glints from the incoming art directly.
    vec3 incoming = texture(source, sampleAt(centre)).rgb;
    vec4 flare = ember.a > .5 ? ember : vec4(mix(incoming, vec3(1.), .42), 1.);
    float now = smoothstep(0., 1., progress) * 1.07 - .01;
    float arrival = unpackRank(timing.rg);
    if (automatic) {
        // Grow out from the image centre, retaining the branching front.
        float radial = length((cell + .5) * pitch - .5 * viewSize) / (.5 * length(viewSize));
        arrival = .46 * arrival + .54 * radial;
        flare = vec4(mix(incoming, vec3(1.), .28), 1.);
    }
    float age = now - arrival;
    float grain = fract(52.982 * fract(dot(cell, vec2(.06711, .00584)) + seed));
    float trail = 1. - smoothstep(0., .052, abs(age));
    float glint = automatic ? .32 * exp(-abs(age) * 60.)
                            : .18 * exp(-abs(timing.b - now) * 110.) * sin(3.141593 * progress);
    if (age < 0.) {
        float sparks = step(.983, grain) * smoothstep(-.017, 0., age) * step(0., now);
        return flare * (glint + .5 * sparks);
    }
    vec2 near = mix(p, viewSize * .5, .024 * (1. - smoothstep(0., 1., progress)));
    vec4 art = texture(source, sampleAt(near));
    return mix(art, flare, trail * (.32 + .39 * grain) + glint);
}

vec4 silhouette(vec2 p, vec2 centre) {
    float relax = 1. - smoothstep(0., 1., progress);
    vec2 uv = sampleAt(mix(p, viewSize * .5, .028 * relax));
    vec2 tile = sampleAt(mix(centre, viewSize * .5, .028 * relax));
    vec3 flow = texture(route, tile).rgb;
    float d = (texture(field, uv).r - .5) * 32. * pixelScale;
    float inside = smoothstep(-.72, .72, d);
    float inner = texture(field, tile).b;
    float arrival = unpackRank(flow.gb);
    float fill = step(inner, smoothstep(.32, .64, progress) * 1.02 - .01);
    float expand = step(arrival, smoothstep(.45, .95, progress) * 1.02 - .01);
    vec4 old = vec4(0., 0., 0., .21 * smoothstep(0., .18, progress));
    vec4 result = mix(old, texture(source, uv), mix(expand, fill, inside));
    float along = texture(route, uv).r;
    float pen = smoothstep(.02, .35, progress);
    float path = step(.001, along) * smoothstep(along - .012, along + .001, pen);
    float stroke = 1. - smoothstep(.21, 1.32, abs(d));
    float opacity = .8 * path * stroke * (1. - smoothstep(.45, .7, progress));
    float tip = 1. - smoothstep(.002, .038, abs(along - pen));
    return mix(result, mix(ink, vec4(1.), .68 * tip), opacity);
}

// Outline without a prepared matte: draw the artwork's own edges, then
// roll the full print flat. No invented subject, map generation or cells.
vec4 inkPrint(vec2 pixel, float t) {
    vec2 p = pixel / viewSize;
    vec2 uv = sampleAt(pixel);
    vec4 art = texture(source, uv);
    vec2 dx = vec2(1.25 / crop.z, 0.);
    vec2 dy = vec2(0., 1.25 / crop.w);
    vec3 gx = texture(source, uv + dx).rgb - texture(source, uv - dx).rgb;
    vec3 gy = texture(source, uv + dy).rgb - texture(source, uv - dy).rgb;
    float edge = smoothstep(.035, .34, dot(gx, gx) + dot(gy, gy));
    float along = .68 * p.x + .32 * p.y;
    float pen = smoothstep(0., .46, t) * 1.12 - .04;
    float trail = 1. - smoothstep(pen - .045, pen, along);
    float light = exp(-36. * abs(pen - along));
    vec4 sketch = vec4(0., 0., 0., .32 * smoothstep(0., .12, t));
    sketch = mix(sketch, mix(ink, vec4(1.), light), edge * trail);
    if (prelude > 0.) return sketch;
    // Project the turned edge onto a cylinder, with a paper reverse and
    // a contact shadow on the as-yet uncoloured sketch.
    vec2 normal = normalize(vec2(1., .48));
    float span = dot(viewSize, normal);
    float radius = min(viewSize.x, viewSize.y) * .048;
    float fold = mix(-2. * radius, span + radius, smoothstep(.21, .98, progress));
    float d = (dot(pixel, normal) - fold) / radius;
    if (d <= 0.) return art;
    if (d >= 1.) return mix(sketch, vec4(0.,0.,0.,1.), .28 * exp(-4. * (d - 1.)));
    float angle = asin(d);
    vec2 turned = pixel + normal * radius * (3.141593 - angle - d);
    vec4 back = texture(source, sampleAt(turned));
    return vec4(mix(vec3(.95), back.rgb, .16) * (.68 + .32 * cos(angle)), 1.);
}

void main() {
    vec2 pixel = qt_TexCoord0 * viewSize;
    vec2 centre = (floor(pixel / 4.) + .5) * 4.;
    vec4 c = outlineMode > 1.5 ? inkPrint(pixel, progress)
           : outlineMode > .5 ? silhouette(pixel, centre) : colonies(pixel, centre);
    if (prelude > 0.) c = mix(c, inkPrint(pixel, prelude * .46), prelude);
    fragColor = c * qt_Opacity;
}
