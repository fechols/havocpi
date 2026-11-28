#version 450
// One pixel of one command (card.vert names the words): the source is a palette column (a fill colour, a
// byte of an eight-bit bitmap, a bit of a one-bit bitmap expanded to two colours); a triangle (f32
// vertices) is a fill of the pixels whose centres it covers; column 0 is the key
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

// A triangle's edges, set up by card.vert. A pixel is inside when its centre is on the inside of every
// edge, or on an edge whose bit in `onedge` is set (spans: left and top inclusive). `precise` keeps the
// edge functions unfused, exactly as shara_gsp::op::triangle_covers computes them.
layout(location = 4) flat in vec4 e01;
layout(location = 5) flat in vec4 e2d0;
layout(location = 6) flat in vec4 d12;
layout(location = 7) flat in vec3 signs;
layout(location = 8) flat in uint onedge;

bool tri_inside(vec2 start, vec2 direction, float sign, uint bit, vec2 q) {
    precise float e = direction.x * (q.y - start.y) - direction.y * (q.x - start.x);
    e *= sign;
    return e > 0.0 || (e == 0.0 && (onedge & bit) != 0u);
}

void main() {
    uint kind = c0.x & 0xffu;
    uint flags = (c0.x >> 8) & 0xffu;
    ivec2 p = ivec2(gl_FragCoord.xy);
    if ((flags & FLAG_SCAN) == 0u) {
        p.x >>= int(pc.shift);
    }
    if (kind == KIND_TRI) {
        vec2 q = vec2(p) + 0.5;
        if (signs.x == 0.0 || !tri_inside(e01.xy, e2d0.zw, signs.x, 1u, q) || !tri_inside(e01.zw, d12.xy, signs.y, 2u, q)
            || !tri_inside(e2d0.xy, d12.zw, signs.z, 4u, q)) {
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
