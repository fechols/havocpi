#version 450
#extension GL_GOOGLE_include_directive : require
#include "globals.glsl"
// The beam's weight table (stages 3 and 4 of docs/crt.md), drawn when the picture's height or the tube's
// spot changes. A scanline's Gaussian spot, integrated exactly over an output pixel's height (erf), gives
// the share of the line's light that lands in the pixel; the spot's sigma is sigma0 (1 + k s), s = L^(2/3)
// growing with the beam current, and sigma0 grows with the focus loss r2 toward the corners. The share
// depends on the pixel's row, on r2 and on s only, so it is tabulated here at s = 0, 1/2 and 1; the beam
// pass takes the quadratic through the three (within 0.001 of the integral between them).
// Row: the beam pass's pixel row. Column: four blocks of LUT_COLUMNS, one for each of the row's scanlines
// from first_line(), each spanning r2 = 0..1. Channels: the share at s = 0, 1/2 and 1, ten bits each, as a
// fraction of g.lut_range (a row thinner than the spot takes more than 1.0 of a line's mean light).
layout(location = 0) out vec4 weights;

// Abramowitz and Stegun 7.1.26, |error| < 1.5e-7.
float erf_as(float x) {
    float s = sign(x);
    x = abs(x);
    float t = 1.0 / (1.0 + 0.3275911 * x);
    float y = 1.0 - (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t * exp(-x * x);
    return s * y;
}

// The share of scanline `l` in the pixel row at gl_FragCoord.y `fy`, for a spot of `sigma` mm.
float share(float sigma, float fy, int l) {
    float pitch = g.picture_mm.y / float(g.lines);        // scanline pitch, mm
    float h = g.picture_mm.y / g.field_size.y;            // the pixel's height, mm
    float scale = 0.70710678 / sigma;
    float top = fy * h - 0.5 * h - (float(l) + 0.5) * pitch;
    return 0.5 * (erf_as((top + h) * scale) - erf_as(top * scale)) * (pitch / h);
}

void main() {
    float block = floor(gl_FragCoord.x / LUT_COLUMNS);
    float r2 = (gl_FragCoord.x - block * LUT_COLUMNS - 0.5) / (LUT_COLUMNS - 1.0);
    float sigma0 = g.spot_sigma_mm * (1.0 + g.spot_focus_k * r2);
    int l = first_line(gl_FragCoord.y) + int(block);
    vec3 w = vec3(0.0);
    if (l >= 0 && l < int(g.lines)) {
        w = vec3(share(sigma0, gl_FragCoord.y, l), share(sigma0 * (1.0 + 0.5 * g.spot_bloom_k), gl_FragCoord.y, l), share(sigma0 * (1.0 + g.spot_bloom_k), gl_FragCoord.y, l));
    }
    weights = vec4(w / g.lut_range, 1.0);
}
