#version 450
#extension GL_GOOGLE_include_directive : require
#include "mon_globals.glsl"
#include "mon_common.glsl"
// Chopper 2's cheaper passes 1 and 2 in one (mon_signal.glsl, mon_spot.glsl): each gun's beam along the
// line, straight from the card.
// - The amplifier: where its response is one scan pixel or two, one bilinear fetch of the card
//   `m.taps[0].x` scan pixels along (monitor_rt.rs `trace_shift`: the Rust side uses this pass only then,
//   and only where the device filters the card's format; an overshoot of a few percent is left out).
// - The spot's width along the line: the three taps of mon_spot.glsl, each such a fetch. A tap between
//   scan pixels blends their voltages, where the two passes blend their currents: the same picture but
//   for edges a scan pixel wide, by a few percent.
// - No noise, no hum, the guns converged (as mon_signal_clean.frag and mon_spot_converged.frag).
// Output: the square root of each gun's current, as mon_spot.glsl.
layout(set = 1, binding = 0) uniform sampler2D card;
layout(location = 0) out vec4 root;

// The current for the voltage at a place in the card: the voltage to the power 2.5.
vec3 current(vec2 at) {
    vec3 v = max(texture(card, at).rgb, vec3(0.0));
    return v * v * sqrt(v);
}

void main() {
    vec2 size = vec2(m.frame.z, m.frame.y);
    vec2 uv = gl_FragCoord.xy / size;
    vec2 u = uv * 2.0 - 1.0;
    // The spot's horizontal sigma in scan pixels (one is a line's height), as a share of the line.
    float o = 1.1 * spot_sigma(0.25, 0.5 * dot(u, u)) * 1.2 / m.frame.x;
    float shift = m.taps[0].x / m.frame.x;
    vec2 at = vec2(uv.x + shift, uv.y);
    vec3 s = 0.478 * current(at) + 0.261 * (current(at - vec2(o, 0.0)) + current(at + vec2(o, 0.0)));
    root = vec4(to_small_float(sqrt(s)), 1.0);
}
