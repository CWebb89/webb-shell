#version 440
// Roll the frozen frame back from the edge nearest the drag origin.
// Sample the reverse at the reflected sheet coordinate, not the new art.
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    float amount;
    vec2 dims;
    vec2 normal;
};
layout(binding = 1) uniform sampler2D source;

void main() {
    vec2 uv = qt_TexCoord0;
    vec2 p = uv * dims;
    float r = min(dims.x, dims.y) * .075;
    float span = dot(abs(normal), dims);
    float projection = dot(p, normal) - dot(min(normal, vec2(0.)), dims);
    float fold = mix(-r, span + 4.*r, amount);
    float d = (projection - fold) / r;
    vec4 c = texture(source, uv);
    if (d < -1.) {
        c = vec4(0., 0., 0., .48 * exp(3.*(d+1.)));
    } else {
        // Material crossing the fold curves through a semicircle and
        // continues as a flat reverse until the leading edge runs out.
        float theta = asin(clamp(-d, 0., 1.));
        float path = 3.141593 - theta + max(0., d);
        vec2 back = (p - normal*r*(path + d)) / dims;
        if (all(greaterThanEqual(back, vec2(0.))) && all(lessThanEqual(back, vec2(1.)))) {
            float light = .64 + .36 * cos(theta);
            c = vec4(mix(vec3(.96), texture(source, back).rgb, .19) * light, 1.);
        } else if (d < 0.) {
            vec2 front = (p - normal*r*(theta+d)) / dims;
            c = vec4(texture(source, front).rgb * (.7 + .3*cos(theta)), 1.);
        }
    }
    fragColor = c * qt_Opacity;
}
