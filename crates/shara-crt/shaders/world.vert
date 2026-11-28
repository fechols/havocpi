#version 450
#extension GL_GOOGLE_include_directive : require
// One corner of a world triangle (shara_crt::frame::WorldVertex), in camera space, to the picture: the
// game's own projection, with reversed depth (near / z) nudged toward the eye by the face's order within
// its model, so a marking painted on a hull stays on top of the hull as it did when faces were painted in
// order.
#include "world_globals.glsl"
layout(location = 0) in vec3 pos;
layout(location = 1) in vec3 normal;
layout(location = 2) in vec4 rgba;
layout(location = 3) in uint info;
layout(location = 0) flat out uint v_info;
layout(location = 1) flat out vec3 v_normal;
layout(location = 2) out vec3 v_pos;
layout(location = 3) flat out vec3 v_rgb;

void main() {
    float order = float((info >> 8) & 255u);
    gl_Position = vec4(w.proj.x * pos.x + w.proj.z * pos.z, w.proj.y * pos.y + w.proj.w * pos.z, w.depth.x * (1.0 + order * w.depth.z), pos.z);
    v_info = info;
    v_normal = normal;
    v_pos = pos;
    v_rgb = rgba.rgb;
}
