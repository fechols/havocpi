#version 450
#extension GL_GOOGLE_include_directive : require
#include "mon_globals.glsl"
#include "mon_common.glsl"
#include "mon_geo.glsl"
// The Monitor tier's tables, at an eighth of the window's resolution, for the face pass to interpolate
// (one pass, two targets: on the Raspberry Pi 5 each pass costs about 0.2 ms of its own).
// - The geometry table: for each texel's window position, the raster position and the glass point, as
//   differences from a flat ideal tube's (mon_geo.glsl).
// - The glass table: rgb is the room light the faceplate adds (diffuse on the grey phosphor layer,
//   mirror-like on the glass, with Fresnel), in the bezel lip's shadow; a is the factor on the picture's
//   light (the longer path through the glass toward the edges, and the lip's shadow).
layout(location = 0) in vec2 uv;   // 0..1 over the window
layout(location = 0) out vec4 table;
layout(location = 1) out vec4 glass_table;

vec4 glass(vec2 screen) {
    const float D = VIEW_DISTANCE;
    float c = curvature();
    vec3 dir = vec3(screen / view_scale(), D);
    float A = c * dot(dir, dir);
    float B = -2.0 * D * (c * D + 1.0);
    float C = c * D * D + 2.0 * D;
    float disc = B * B - 4.0 * A * C;
    float t = disc > 0.0 ? 2.0 * C / (-B + sqrt(disc)) : 1.0;
    vec3 P = vec3(0.0, 0.0, -D) + dir * t;
    vec3 view = normalize(dir);
    vec3 normal = normalize(c * P - vec3(0.0, 0.0, 1.0));
    float cos_v = clamp(dot(-view, normal), 0.0, 1.0);
    float k = 1.0 - cos_v;
    float fresnel = 0.04 + 0.96 * (k * k) * (k * k) * k;
    vec3 light = m.out_.z * (vec3(0.0028, 0.0031, 0.0030) + fresnel * room(reflect(view, normal)));
    // RTGL1's order: the picture darkened toward the edges, the room light added, both in the lip's shadow.
    vec2 n = P.xy / face_half_size();
    float lip = mix(0.45, 1.0, smoothstep(0.0, 0.03, -face_sd(P.xy)));
    return vec4(light * lip, (1.0 - 0.05 * dot(n, n)) * lip);
}

void main() {
    vec2 screen = screen_of(uv * m.span.zw);
    Geom g = geom(screen);
    table = vec4(raster(g.q_phosphor) - u_reference(screen), g.q - q_reference(screen));
    glass_table = glass(screen);
}
