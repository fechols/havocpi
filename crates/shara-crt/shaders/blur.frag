#version 450
#extension GL_GOOGLE_include_directive : require
#include "globals.glsl"
// One direction of the separable Gaussian glow (stage 9 of docs/crt.md: halation and phosphor-layer
// scatter).
layout(set = 1, binding = 0) uniform sampler2D src;
layout(push_constant) uniform Push { vec2 direction; } pc;   // (1, 0) or (0, 1) in texels
layout(location = 0) out vec4 dst;

void main() {
    vec2 size = vec2(textureSize(src, 0));
    vec2 uv = gl_FragCoord.xy / size;
    vec2 texel = pc.direction / size;
    float sigma = max(g.glow_sigma_px, 0.5);
    int pairs = int(min(ceil(1.5 * sigma), 12.0));
    // The weight of tap k is q^(k^2), q = exp(-1 / 2 sigma^2), built up by multiplication; taps 2j - 1 and
    // 2j on each side are fetched as one bilinear tap between them.
    float q = exp(-0.5 / (sigma * sigma));
    float q2 = q * q;
    float w = q;          // q^(k^2), k = 1
    float ratio = q * q2; // q^(2k + 1)
    vec3 acc = texture(src, uv).rgb;
    float wsum = 1.0;
    for (int j = 1; j <= pairs; j++) {
        float w_near = w;
        w *= ratio;
        ratio *= q2;
        float w_far = w;
        w *= ratio;
        ratio *= q2;
        float pair = w_near + w_far;
        vec2 at = (float(2 * j - 1) + w_far / pair) * texel;
        acc += pair * (texture(src, uv + at).rgb + texture(src, uv - at).rgb);
        wsum += 2.0 * pair;
    }
    dst = vec4(acc / wsum, 1.0);
}
