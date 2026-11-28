// The Monitor tier, pass 1: the video signal, a texel for every scan pixel of every line.
// The card's DAC holds each scan pixel's value for its clock. The video amplifier is an underdamped
// second-order low-pass: causal, so edges smear and ring to the right, in the scan direction. Every texel
// sits at the middle of its scan pixel, so its response to the six scan pixels around it is the same six
// weights everywhere (monitor_rt.rs `amplifier_taps`; only the non-zero ones are read, `nonzero_taps`).
// Noise and a rolling hum bar ride on the signal.
// Misconvergence comes later (mon_spot.frag). A scan of fewer lines than the card has (monitor_rt.rs
// `scan_size`) takes each scan pixel's value from the card bilinearly: the picture filtered down.
// Output: each gun's beam current (the voltage to the power 2.5).
layout(set = 1, binding = 0) uniform sampler2D card;
layout(location = 0) out vec4 current;

void main() {
    int last = int(m.frame.x) - 1;
    int k0 = int(gl_FragCoord.x) + int(m.taps[1].z);
    int y = int(gl_FragCoord.y);
    // Every fetch is made, from a clamped column; the blanking outside the line is a weight.
    vec3 v = vec3(0.0);
    // Each scan pixel's place in the card (texel centres when the scan is the card's own size, which a
    // bilinear fetch returns exactly).
    vec2 card_size = vec2(m.seed.zw);
    vec2 to_card = card_size / m.frame.xy;
    float cy = (float(y) + 0.5) * to_card.y / card_size.y;
    int count = int(m.taps[1].w);
    for (int j = 0; j < count; j++) {
        int k = k0 + j;
        float cx = (float(clamp(k, 0, last)) + 0.5) * to_card.x / card_size.x;
        vec3 held = texture(card, vec2(cx, cy)).rgb * (float(k >= 0) * float(k <= last));
        v += m.taps[j >> 2][j & 3] * held;
    }
    // Noise, uncorrelated between frames (two uniform halves of one hash: a triangular distribution),
    // and the mains hum: a faint bar slowly rolling through the picture.
#ifndef SIGNAL_CLEAN
    ivec2 pix = ivec2(gl_FragCoord.xy);
    uint h = hash(uint(pix.x) + hash(uint(pix.y) ^ m.seed.x));
    v += m.misc.y * (float(h & 65535u) + float(h >> 16)) * (1.0 / 65536.0) - m.misc.y;
    v *= 1.0 + m.yoke.w * sin(6.2831853 * ((float(y) + 0.5) / m.frame.y - 0.6 * m.edge.w));
#endif
    current = vec4(to_small_float(pow(max(v, vec3(0.0)), vec3(2.5))), 1.0);
}
