#version 450
#extension GL_GOOGLE_include_directive : require
#include "globals.glsl"
// The shadow mask as a table (stage 10 of docs/crt.md): the share of a window pixel that each gun's dots
// cover, for a pixel centred at each point of one period of the lattice (two columns of triads by one hole
// pitch, MASK_SIZE texels). The lattice is the same everywhere on the glass, so the composite pass reads
// this with one repeating tap where it would average the lattice over the pixel itself. Drawn when the
// window's pixels or the mask change. A texel holds the share times `g.mask_table.w` (one over the largest
// share a pixel of this size can have), to use its ten bits.
layout(location = 0) out vec4 table;

// Transmission of the three dots at a point of the lattice: columns of triads (R, G, B dots side by side),
// alternate columns staggered by half a hole pitch.
vec3 lattice(vec2 mm) {
    vec2 pitch = g.mask_pitch_mm;
    float col = floor(mm.x / pitch.x);
    float yoff = mod(col, 2.0) * 0.5 * pitch.y;
    vec2 cell = vec2(mm.x - col * pitch.x, mod(mm.y - yoff, pitch.y));
    float r = g.mask_dot_mm * 0.5;
    vec3 t;
    for (int k = 0; k < 3; k++) {
        vec2 centre = vec2(pitch.x * (float(k) * 2.0 + 1.0) / 6.0, pitch.y * 0.5);
        t[k] = distance(cell, centre) < r ? 1.0 : 0.0;
    }
    return t;
}

const int SAMPLES = 16;

void main() {
    vec2 period = vec2(2.0 * g.mask_pitch_mm.x, g.mask_pitch_mm.y);
    vec2 mm = gl_FragCoord.xy / MASK_SIZE * period;
    vec2 footprint = g.picture_mm / g.picture_size;   // mm per window pixel
    vec3 acc = vec3(0.0);
    for (int j = 0; j < SAMPLES; j++) {
        for (int i = 0; i < SAMPLES; i++) {
            acc += lattice(mm + ((vec2(i, j) + 0.5) / float(SAMPLES) - 0.5) * footprint);
        }
    }
    table = vec4(acc / float(SAMPLES * SAMPLES) * g.mask_table.w, 1.0);
}
