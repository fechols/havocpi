#version 450
#extension GL_GOOGLE_include_directive : require
// One corner of a world triangle into a shadow map (depth only): camera space to the map's clip space.
// The backdrop's map (BACKDROP_MAP) is drawn where the backdrop was when its shape last changed.
#include "world_globals.glsl"
layout(push_constant) uniform Push {
    int layer;
} pc;
layout(location = 0) in vec3 pos;

void main() {
    vec3 p = pc.layer == BACKDROP_MAP ? pos - w.backdrop.xyz : pos;
    gl_Position = w.light[pc.layer] * vec4(p, 1.0);
}
