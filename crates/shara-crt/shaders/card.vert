#version 450
// The card (docs/a2410.md "The card is a GPU program"): one quad per recorded command, drawn in recording
// order into the frame, an RGBA8 image of the scan-out's size. The instance is the command's sixteen words
// (shara_gsp::op::ImageCmd::words, OverlayCmd::words):
//   c0: kind | flags << 8 | alpha << 16;  fcolor | bcolor << 16;  x | y << 16;  w | h << 16
//   c1: base, pitch, sx, sy            c2: abase, apitch, ox, oy
//   c3: src_w | src_h << 16;  zw | zh << 16;  dw | dh << 16;  0
// An image command's rectangle is in wide image pixels, each `1 << shift` scan pixels across; an overlay
// command's (FLAG_SCAN) is in scan pixels.
layout(location = 0) in uvec4 a0;
layout(location = 1) in uvec4 a1;
layout(location = 2) in uvec4 a2;
layout(location = 3) in uvec4 a3;
layout(push_constant) uniform Push {
    vec2 scale;  // 2 / the frame's size in scan pixels
    uint shift;  // log2 of the scan pixels per image pixel
} pc;
layout(location = 0) flat out uvec4 c0;
layout(location = 1) flat out uvec4 c1;
layout(location = 2) flat out uvec4 c2;
layout(location = 3) flat out uvec4 c3;

const uint FLAG_SCAN = 4u;

void main() {
    uint s = ((a0.x >> 8) & FLAG_SCAN) != 0u ? 0u : pc.shift;
    vec2 origin = vec2(float((a0.z & 0xffffu) << s), float(a0.z >> 16));
    vec2 size = vec2(float((a0.w & 0xffffu) << s), float(a0.w >> 16));
    vec2 corner = vec2(float(gl_VertexIndex & 1), float(gl_VertexIndex >> 1));
    gl_Position = vec4((origin + corner * size) * pc.scale - 1.0, 0.0, 1.0);
    c0 = a0;
    c1 = a1;
    c2 = a2;
    c3 = a3;
}
