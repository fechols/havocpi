#version 450
// The Monitor tier's glow, down: the second half of each Gaussian (mon_glow_h.frag), and the halation the
// face's light gets: RTGL1's shares of the near and wide glow, in one pass with three targets.
layout(set = 0, binding = 0) uniform sampler2D near_h;
layout(set = 0, binding = 1) uniform sampler2D wide_h;
layout(push_constant) uniform Push { float near; float wide; } pc;   // sigmas in texels
layout(location = 0) out vec4 near;
layout(location = 1) out vec4 wide;
layout(location = 2) out vec4 halation;

vec3 blur(sampler2D src, vec2 uv, vec2 step) {
    vec3 sum = vec3(0.0);
    float wsum = 0.0;
    for (int k = -6; k <= 6; k++) {
        float x = float(k) / 2.5;
        float w = exp(-0.5 * x * x);
        sum += w * texture(src, uv + step * float(k)).rgb;
        wsum += w;
    }
    return sum / wsum;
}

void main() {
    vec2 size = vec2(textureSize(near_h, 0));
    vec2 uv = gl_FragCoord.xy / size;
    vec3 n = blur(near_h, uv, vec2(0.0, max(pc.near, 0.05) / 2.5 / size.y));
    vec3 w = blur(wide_h, uv, vec2(0.0, max(pc.wide, 0.05) / 2.5 / size.y));
    near = vec4(n, 1.0);
    wide = vec4(w, 1.0);
    halation = vec4(0.035 * n + 0.015 * w, 1.0);
}
