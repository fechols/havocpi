#version 450
#extension GL_GOOGLE_include_directive : require
#include "pq.glsl"
// The "Off" tier on an HDR10 output: off.frag's picture, its sRGB colours shown at the output's paper
// white in BT.2020 primaries on the PQ curve.
layout(set = 0, binding = 0) uniform sampler2D card;
layout(push_constant) uniform Push {
    vec2 picture_origin; // window pixels
    vec2 picture_size;
    vec2 scan;           // the frame's size: scan_width, height
    float white;         // paper white in units of 10000 nits
} pc;
layout(location = 0) out vec4 color;

void main() {
    vec2 p = (gl_FragCoord.xy - pc.picture_origin) / pc.picture_size;
    if (any(lessThan(p, vec2(0.0))) || any(greaterThanEqual(p, vec2(1.0)))) {
        color = vec4(0.0, 0.0, 0.0, 1.0);
        return;
    }
    ivec2 s = ivec2(floor(p * pc.scan));
    s = clamp(s, ivec2(0), ivec2(pc.scan) - 1);
    vec3 c = texelFetch(card, s, 0).rgb;
    vec3 lin = mix(c / 12.92, pow((c + 0.055) / 1.055, vec3(2.4)), step(0.04045, c));
    // BT.709 primaries to BT.2020 (both D65).
    vec3 wide = vec3(dot(vec3(0.627404, 0.329283, 0.043313), lin), dot(vec3(0.069097, 0.919540, 0.011362), lin), dot(vec3(0.016391, 0.088013, 0.895595), lin));
    color = vec4(pq_encode(wide * pc.white), 1.0);
}
