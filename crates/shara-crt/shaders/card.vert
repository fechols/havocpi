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
// A triangle's edges, set up once per command (card.frag): each edge's start and direction in the order
// both triangles sharing it take them (shara_gsp::op::edge), the sign that makes the triangle's inside
// positive, and whether a pixel centre on the edge is inside (bit i: left or top edge).
layout(location = 4) flat out vec4 e01;   // start 0, start 1
layout(location = 5) flat out vec4 e2d0;  // start 2, direction 0
layout(location = 6) flat out vec4 d12;   // direction 1, direction 2
layout(location = 7) flat out vec3 signs;
layout(location = 8) flat out uint onedge;

const uint FLAG_SCAN = 4u;
const uint KIND_TRI = 4u;

// One edge a -> b: its canonical start and direction, and -1 when it is taken reversed.
float canonical(vec2 a, vec2 b, out vec2 start, out vec2 direction) {
    bool flip = b.y < a.y || (b.y == a.y && b.x < a.x);
    start = flip ? b : a;
    vec2 r = flip ? a : b;
    precise vec2 d = r - start;
    direction = d;
    return flip ? -1.0 : 1.0;
}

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
    e01 = vec4(0.0);
    e2d0 = vec4(0.0);
    d12 = vec4(0.0);
    signs = vec3(0.0);
    onedge = 0u;
    if ((a0.x & 0xffu) == KIND_TRI) {
        vec2 v[3] = vec2[3](uintBitsToFloat(a2.zw), uintBitsToFloat(a3.xy), uintBitsToFloat(a3.zw));
        vec2 s[3];
        vec2 d[3];
        float f[3];
        for (int i = 0; i < 3; i++) {
            f[i] = canonical(v[i], v[(i + 1) % 3], s[i], d[i]);
        }
        // The area: edge 0's function at the third vertex.
        precise float area = (d[0].x * (v[2].y - s[0].y) - d[0].y * (v[2].x - s[0].x)) * f[0];
        if (area != 0.0) {
            float sign = area > 0.0 ? 1.0 : -1.0;
            for (int i = 0; i < 3; i++) {
                // The edge's own direction (a -> b) with the inside on its right.
                vec2 own = d[i] * f[i] * sign;
                if (own.y < 0.0 || (own.y == 0.0 && own.x > 0.0)) {
                    onedge |= 1u << uint(i);
                }
            }
            signs = vec3(f[0], f[1], f[2]) * sign;
        }
        e01 = vec4(s[0], s[1]);
        e2d0 = vec4(s[2], d[0]);
        d12 = vec4(d[1], d[2]);
    }
}
