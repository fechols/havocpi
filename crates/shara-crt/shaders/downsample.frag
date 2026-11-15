#version 450
#extension GL_GOOGLE_include_directive : require
#include "globals.glsl"
// The glow's source: the light of the video signal averaged over four scan pixels by four scanlines (the
// glow is a 2 mm Gaussian, and such a block is 1.5 mm: its size follows the tube, not the window). The
// beam spreads a line's light down the screen without changing its sum, so the signal's light is the
// picture's.
layout(set = 1, binding = 0) uniform sampler2D src;   // decode.frag: the cube root of each gun's light
layout(location = 0) out vec4 dst;

void main() {
    // Sixteen texels of the signal, each at its centre (the sampler takes the nearest). Where the scan-out
    // is not a multiple of four wide the last block reaches past it: nothing is lit there (wx, wy).
    // The signal has a column per column of the beam pass: `per` of them to a scan pixel when
    // supersampled, of which the middle one is taken. In floats throughout: V3D has no integer multiply
    // or divide.
    vec2 size = vec2(g.field_size.x, g.scan.y);
    float per = max(floor(size.x / g.scan.x), 1.0);
    vec2 pitch = vec2(per, 1.0) / size;
    vec2 base = (floor(gl_FragCoord.xy) * 4.0 * vec2(per, 1.0) + vec2(floor(per * 0.5) + 0.5, 0.5)) / size;
    vec2 first = floor(gl_FragCoord.xy) * 4.0 + 0.5;
    vec4 wx = step(first.x + vec4(0.0, 1.0, 2.0, 3.0), vec4(g.scan.x));
    vec4 wy = step(first.y + vec4(0.0, 1.0, 2.0, 3.0), vec4(g.scan.y));
    vec3 acc = vec3(0.0);
    vec3 u;
#define TAP(i, j) u = texture(src, base + vec2(i, j) * pitch).rgb; acc += u * u * u * (wx[i] * wy[j]);
#define ROW(j) TAP(0, j) TAP(1, j) TAP(2, j) TAP(3, j)
    ROW(0) ROW(1) ROW(2) ROW(3)
    dst = vec4(acc / 16.0, 1.0);
}
