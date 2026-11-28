#version 450
// The Monitor tier's glow source: the beam current averaged over blocks of signal texels (monitor_rt.rs
// `GLOW_BLOCK`), with one bilinear fetch of the spot pass's roots for each 2 x 2 texels (squared: about
// their mean current).
layout(set = 0, binding = 0) uniform sampler2D src;
layout(location = 0) out vec4 dst;

// monitor_rt.rs GLOW_BLOCK.
const vec2 BLOCK = vec2(4.0, 4.0);

void main() {
    vec2 size = vec2(textureSize(src, 0));
    vec2 base = floor(gl_FragCoord.xy) * BLOCK;
    vec3 acc = vec3(0.0);
    for (int j = 0; j < int(BLOCK.y) / 2; j++) {
        for (int i = 0; i < int(BLOCK.x) / 2; i++) {
            vec3 r = texture(src, (base + vec2(float(i) * 2.0 + 1.0, float(j) * 2.0 + 1.0)) / size).rgb;
            acc += r * r;
        }
    }
    dst = vec4(acc / (BLOCK.x * BLOCK.y / 4.0), 1.0);
}
