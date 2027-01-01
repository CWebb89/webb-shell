#version 440
// Ship the baked shader with the shell; no shader tools needed at runtime.
// From assets/: qsb --glsl "100 es,120,150" --qsbversion 64 -o filament.frag.qsb filament.frag
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    float boreRadius;
    vec4 surface;  // screen size, strip top and height
    vec4 crop;     // Image.PreserveAspectCrop painted rect
    vec4 layers;   // total, completed, cooling span, final settle
    vec4 tool;     // brass tip x/y, progress within pass, direction
};
layout(binding = 1) uniform sampler2D source;

void main() {
    vec2 p = vec2(qt_TexCoord0.x * surface.x, surface.z + qt_TexCoord0.y * surface.w);
    float pitch = surface.y / layers.x;
    // Match Math.round at shared QML boundaries, even on half-pixel ties.
    float row = min(layers.y, floor((surface.y - floor(p.y) - 0.5) / pitch));
    float bed = floor((layers.x - row) * pitch + 0.5);
    float top = floor((layers.x - row - 1.0) * pitch + 0.5);
    bool forming = row == layers.y;

    float coverage = 1.0;
    float meniscus = 0.0;
    float neck = 0.0;
    float v = (p.y - top) / (bed - top);
    vec2 sampleAt = p;
    if (forming) {
        // Work in layer heights, mirrored about the actual orifice. Start
        // inside the brass so the strand stays attached at subpixel positions.
        float x = (tool.x - p.x) * tool.w / pitch;
        float y = (p.y - tool.y) / pitch;
        float r = boreRadius / pitch;
        float gap = (top - tool.y) / pitch;
        float base = (bed - tool.y) / pitch;

        // Two tangential bends: a tight inside radius rolls over the top
        // of the strand, a wider outside arc lays it flat on the bed.
        float bend = 0.38;
        vec2 inner = vec2(x - r, gap - y) - bend;
        float upper = length(min(inner, vec2(0.0))) - bend;
        vec2 outer = vec2((0.92 - x) / (0.92 + r), (y - 0.20) / (base - 0.20));
        float lower = (1.0 - length(max(outer, vec2(0.0)))) * (base - 0.20);
        float edge = min(min(upper, lower) * pitch, p.y - tool.y + 1.5);
        coverage = smoothstep(-0.5, 0.5, edge);

        // Let the highlight and image follow the bend, then merge back
        // into the screen-registered layer without sliding the print.
        float flow = 1.0 - smoothstep(0.1, 0.92, x);
        float thickness = max(upper + lower, 0.001);
        float across = clamp(upper / thickness, 0.0, 1.0);
        neck = flow * (1.0 - smoothstep(0.1, 0.65, thickness));
        v = mix(v, across, flow);
        meniscus = flow * smoothstep(0.56, 1.0, across);
        sampleAt.y = mix(top, bed, v);
    }

    // Derive age from the path, not a per-row timer. The cooling wave
    // continues in the previous direction after each reversal.
    float back = layers.y - row;
    float along = (p.x + pitch) / (surface.x + 2.0 * pitch);
    float deposited = mod(row, 2.0) == 0.0 ? along : 1.0 - along;
    float age = max(0.0, back + tool.z - deposited);
    float hot = 1.0 - smoothstep(0.0, 0.26, age);
    float relief = (1.0 - smoothstep(0.0, layers.z, age)) * (1.0 - layers.w);

    // Rounded section under grazing light. Keep the wallpaper registered
    // to the screen, including on reverse passes and non-integral crops.
    v = clamp(v, 0.0, 1.0);
    // Broaden the reflection on the narrow stream so it stays visible
    // even where the whole cross-section is only a couple of pixels.
    float rim = 1.0 - smoothstep(0.0, 0.075 + 0.30 * neck, abs(v - (0.14 + 0.22 * neck)));
    float shine = 0.095 * (1.0 - smoothstep(0.0, 0.42, v))
                + (0.14 + 0.27 * hot) * rim
                + 0.055 * smoothstep(0.74, 0.94, v);
    float shade = 0.25 * meniscus + 0.32 * smoothstep(0.48, 1.0, v)
                + 0.24 * (1.0 - smoothstep(0.0, 0.08, v))
                + 0.18 * smoothstep(0.89, 1.0, v);

    vec4 texel = texture(source, (sampleAt - crop.xy) / crop.zw);
    vec3 bead = mix(texel.rgb * (1.0 - shade), vec3(texel.a), shine);
    // The brass reflects in the wet neck, not along the cold seam.
    float contact = forming ? 1.0 - smoothstep(0.0, 1.0, length(p - tool.xy) / pitch) : 0.0;
    bead = mix(bead, vec3(1.0, 0.72, 0.32) * texel.a, 0.52 * contact);
    bead = mix(bead, vec3(texel.a), contact * (0.48 * rim + 0.42 * meniscus));
    fragColor = vec4(mix(texel.rgb, bead, relief), texel.a) * (coverage * qt_Opacity);
}
