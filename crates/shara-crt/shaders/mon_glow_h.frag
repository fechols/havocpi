#version 450
// The Monitor tier's glow, across: RTGL1's 13-tap Gaussian of the glow's source at two widths, the
// halation's (near) and the veiling glare's (wide), in one pass with two targets.
layout(set = 0, binding = 0) uniform sampler2D src;
layout(push_constant) uniform Push { float near; float wide; } pc;   // sigmas in texels
layout(location = 0) out vec4 near;
layout(location = 1) out vec4 wide;

vec3 blur(vec2 uv, vec2 step) {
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
    vec2 size = vec2(textureSize(src, 0));
    vec2 uv = gl_FragCoord.xy / size;
    near = vec4(blur(uv, vec2(max(pc.near, 0.05) / 2.5 / size.x, 0.0)), 1.0);
    wide = vec4(blur(uv, vec2(max(pc.wide, 0.05) / 2.5 / size.x, 0.0)), 1.0);
}
