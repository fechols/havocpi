#version 450
#extension GL_GOOGLE_include_directive : require
#include "globals.glsl"
// The sRGB output's code as a table (stage 12 of docs/crt.md): the soft shoulder below the output's peak
// and the sRGB curve, for light from 0 to TONE_MAX peaks across TONE_SIZE texels of one row. The beam pass
// reads it once per gun with a linear tap in place of an exp and a pow per gun and pixel (within 0.03 of
// an eight-bit step of the curve, at the foot of its power segment; the linear segment is exact).
#include "encode.glsl"
layout(location = 0) out vec4 code;

void main() {
    float x = (gl_FragCoord.x - 0.5) / (TONE_SIZE - 1.0) * TONE_MAX;
    code = vec4(encode(shoulder(vec3(x))), 1.0);
}
