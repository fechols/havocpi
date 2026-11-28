#version 450
#extension GL_GOOGLE_include_directive : require
// One pixel of a world face: its colour, darkened where the sun does not reach it. A face turned
// away from the sun is in its own shadow; otherwise the shadow maps say whether anything (another object
// or another part of the same one) lies between it and the sun: the cascade its depth falls in, or the
// backdrop's own map. Each map is compared at the four texels around the point, mixed by where it lies
// between them (the device has no filtering on 32-bit depth; a texel is about a pixel of the picture).
#include "world_globals.glsl"
layout(set = 0, binding = 1) uniform sampler2DArray shadows;
layout(set = 0, binding = 2) uniform sampler2DArray far_shadows;
layout(location = 0) flat in uint v_info;
layout(location = 1) flat in vec3 v_normal;
layout(location = 2) in vec3 v_pos;
layout(location = 3) flat in vec3 v_rgb;
layout(location = 0) out vec4 color;

// How much of the sun the point `p` (camera space) receives in map `map` (layer `layer` of `maps`,
// `size` texels across), looked up a little along the face's normal (`texel` world units a texel): 1
// lit, 0 in shadow.
float sunlight(sampler2DArray maps, int map, int layer, int size, vec3 p, float texel, float facing) {
    // Farther off the surface the more the light grazes it: one texel of the map spans more depth there.
    vec3 q = p + v_normal * texel * (1.5 + 4.0 * (1.0 - facing));
    vec4 l = w.light[map] * vec4(q, 1.0);
    vec2 t = (l.xy * 0.5 + 0.5) * float(size) - 0.5;
    if (any(lessThan(t, vec2(-1.0))) || any(greaterThan(t, vec2(float(size)))) || l.z >= 1.0) {
        return 1.0;
    }
    float depth = l.z - w.depth.w;
    ivec2 base = ivec2(floor(t));
    vec2 f = t - vec2(base);
    // The four texels around the point, mixed by where it lies between them: the edge moves smoothly
    // across a texel.
    vec4 lit;
    for (int k = 0; k < 4; k++) {
        ivec2 at = clamp(base + ivec2(k & 1, k >> 1), ivec2(0), ivec2(size - 1));
        lit[k] = depth <= texelFetch(maps, ivec3(at, layer), 0).r ? 1.0 : 0.0;
    }
    return mix(mix(lit.x, lit.y, f.x), mix(lit.z, lit.w, f.x), f.y);
}

void main() {
    vec3 rgb = v_rgb;
    uint flags = v_info & 255u;
    float lit = 1.0;
    if ((flags & WORLD_UNSHADOWED) == 0u) {
        float facing = dot(v_normal, w.sun.xyz);
        if (facing <= 0.0) {
            lit = 0.0;
        } else if ((flags & WORLD_BACKDROP) != 0u) {
            lit = sunlight(far_shadows, BACKDROP_MAP, 2, 1024, v_pos - w.backdrop.xyz, w.backdrop.w, facing);
        } else if (v_pos.z <= w.splits.x) {
            lit = sunlight(shadows, 0, 0, 2048, v_pos, w.texel.x, facing);
        } else if (v_pos.z <= w.splits.y) {
            lit = sunlight(far_shadows, 1, 0, 1024, v_pos, w.texel.y, facing);
        } else if (v_pos.z <= w.splits.z) {
            lit = sunlight(far_shadows, 2, 1, 1024, v_pos, w.texel.z, facing);
        }
    }
    color = vec4(rgb * mix(w.depth.y, 1.0, lit), 1.0);
}
