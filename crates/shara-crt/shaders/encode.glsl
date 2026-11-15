// The output's code for light in units of its peak: the sRGB curve of an eight-bit output, or,
// where OUTPUT_HDR is defined, HDR10's PQ curve (the peak is `g.pq_scale` of 10000 nits). Included by the
// passes that write the code: the beam (HDR10), the sRGB table and the composite.
// The soft shoulder: light above 0.8 of the peak approaches the peak without reaching it.
vec3 shoulder(vec3 x) {
    vec3 soft = 0.8 + 0.2 * (1.0 - exp(-(x - 0.8) / 0.2));
    return mix(x, soft, step(0.8, x));
}

#ifdef OUTPUT_HDR
#include "pq.glsl"
vec3 encode(vec3 lin) { return pq_encode(lin * g.pq_scale); }
#else
// The sRGB encoding, exactly. (A square-root fit was tried for the Raspberry Pi's V3D and was slower there:
// docs/validation.md, 2026-11-15.)
vec3 encode(vec3 lin) {
    lin = clamp(lin, 0.0, 1.0);
    vec3 lo = lin * 12.92;
    vec3 hi = 1.055 * pow(lin, vec3(1.0 / 2.4)) - 0.055;
    return mix(lo, hi, step(0.0031308, lin));
}
#endif
