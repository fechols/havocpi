#version 450
// One pixel of one command (card.vert names the words): the source is a palette column (a fill colour, a
// byte of an eight-bit bitmap, a bit of a one-bit bitmap expanded to two colours); a triangle is a fill of
// the pixels whose centres it covers; column 0 is the key
// colour when the command is transparent; the output is the palette's colour with the command's alpha,
// which the Blend pipeline mixes over the frame and the Replace pipeline ignores.
layout(set = 0, binding = 0) uniform usampler2DArray store;  // the bitmap store: byte a at (a & 4095, (a >> 12) & 4095, a >> 24)
layout(set = 0, binding = 1) uniform sampler2D palette;      // 256 entries, then the three overlay colours
layout(push_constant) uniform Push {
    vec2 scale;
    uint shift;
} pc;
layout(location = 0) flat in uvec4 c0;
layout(location = 1) flat in uvec4 c1;
layout(location = 2) flat in uvec4 c2;
layout(location = 3) flat in uvec4 c3;
layout(location = 0) out vec4 color;

const uint KIND_FILL = 0u;
const uint KIND_EXPAND = 2u;
const uint KIND_ZOOM = 3u;
const uint KIND_TRI = 4u;
const uint FLAG_TRANSPARENT = 1u;
const uint FLAG_BLEND = 2u;
const uint FLAG_SCAN = 4u;

uint store_byte(uint a) { return texelFetch(store, ivec3(int(a & 4095u), int((a >> 12) & 4095u), int(a >> 24)), 0).r; }

// Twice the edge function of a -> b at q, the doubled pixel centre (shara_gsp::op::triangle_covers).
int tri_edge(ivec2 a, ivec2 b, ivec2 q) { return (b.x - a.x) * (q.y - 2 * a.y) - (b.y - a.y) * (q.x - 2 * a.x); }

// Inside the edge, or on it with the triangle to its right (spans: left inclusive, right exclusive).
bool tri_inside(ivec2 a, ivec2 b, ivec2 q, int sign) {
    int e = tri_edge(a, b, q) * sign;
    return e > 0 || (e == 0 && (b.y - a.y) * sign < 0);
}

void main() {
    uint kind = c0.x & 0xffu;
    uint flags = (c0.x >> 8) & 0xffu;
    ivec2 p = ivec2(gl_FragCoord.xy);
    if ((flags & FLAG_SCAN) == 0u) {
        p.x >>= int(pc.shift);
    }
    if (kind == KIND_TRI) {
        ivec2 a = ivec2(int(c2.z), int(c2.w));
        ivec2 b = ivec2(int(c3.x), int(c3.y));
        ivec2 c = ivec2(int(c3.z), int(c3.w));
        int area = tri_edge(a, b, 2 * c);
        int sign = area > 0 ? 1 : -1;
        ivec2 q = 2 * p + 1;
        if (area == 0 || !tri_inside(a, b, q, sign) || !tri_inside(b, c, q, sign) || !tri_inside(c, a, q, sign)) {
            discard;
        }
    }
    // The position in the command's rectangle, then in its source.
    ivec2 s = p - ivec2(int(c0.z & 0xffffu), int(c0.z >> 16)) + ivec2(int(c1.z), int(c1.w));
    uint column = c0.y & 0xffffu;
    if (kind == KIND_ZOOM) {
        // shara_gsp::op::zoom_source: nearest replication or collapse, skipped outside the source bitmap.
        ivec2 d = p - ivec2(int(c2.z), int(c2.w));
        s = ivec2(int(uint(d.x) * (c3.y & 0xffffu) / (c3.z & 0xffffu)), int(uint(d.y) * (c3.y >> 16) / (c3.z >> 16))) + ivec2(int(c1.z), int(c1.w));
        if (s.x < 0 || s.y < 0 || uint(s.x) >= (c3.x & 0xffffu) || uint(s.y) >= (c3.x >> 16)) {
            discard;
        }
    }
    if (kind == KIND_EXPAND) {
        uint bits = store_byte(c1.x + uint(s.y) * c1.y + (uint(s.x) >> 3));
        column = (bits & (0x80u >> (uint(s.x) & 7u))) != 0u ? column : c0.y >> 16;
    } else if (kind != KIND_FILL && kind != KIND_TRI) {
        column = store_byte(c1.x + uint(s.y) * c1.y + uint(s.x));
    }
    if ((flags & FLAG_TRANSPARENT) != 0u && column == 0u) {
        discard;
    }
    float alpha = 1.0;
    if ((flags & FLAG_BLEND) != 0u) {
        // shara_gsp::pixel::effective_alpha: the command's alpha scaled by its map, read where the colour is.
        uint map = c2.x != 0u && kind != KIND_EXPAND ? store_byte(c2.x + uint(s.y) * c2.y + uint(s.x)) : 255u;
        alpha = floor((float((c0.x >> 16) & 0xffu) * float(map) + 127.0) / 255.0) / 255.0;
        if (alpha == 0.0) {
            discard;
        }
    }
    color = vec4(texelFetch(palette, ivec2(int(column), 0), 0).rgb, alpha);
}
