// Stages 5 to 7, 9, 11 and 12 of docs/crt.md: the electron beam down the screen, and the light it leaves
// as the display's code. Every output pixel takes its share of the light of the four nearest scanlines:
// each line's Gaussian spot integrated over the pixel's height, the spot blooming with beam current and
// defocusing toward the corners (the shares are tabulated by beam_lut.frag). The light along each scanline
// (video path, misconvergence, the tube's transfer) comes from decode.frag, one texel per column of this
// pass. Then what depends on the place on the glass only as slowly as the tube does, here at half the
// window's pixels: the glow, the corner darkening, P22 light to the output's primaries, the soft shoulder
// below the output's peak and the output's encoding.
// Output: the display's code (sRGB, or PQ where OUTPUT_HDR is defined), ten bits a gun, which show.frag
// stretches over the picture. Where OUTPUT_LIGHT is defined (beam_light.frag, for a tube with its mask or
// its curvature on) the pass stops before the colours: it writes the square root of each gun's light, and
// composite.frag does the rest for every window pixel, the mask first.
layout(set = 1, binding = 0) uniform sampler2D video;      // the cube root of each gun's light
layout(set = 1, binding = 1) uniform sampler2D glow;       // light
layout(set = 1, binding = 2) uniform sampler2D lut;        // beam_lut.frag
layout(location = 0) out vec4 field;

layout(set = 1, binding = 3) uniform sampler2D tone;       // tone_lut.frag (the sRGB output)

#ifdef OUTPUT_HDR
#include "encode.glsl"
#endif

void main() {
    ivec2 px = ivec2(gl_FragCoord.xy);
    vec2 p = gl_FragCoord.xy / g.field_size;             // 0..1 over the picture
    vec2 c = p * 2.0 - 1.0;
    // The distance from the centre in units of a 4:3 picture's half-width at this picture's height, 1 at
    // the corners: a wider tube defocuses and darkens the same per mm, so its picture is a wider section
    // of the same glass, not a stretched 4:3.
    vec2 unit = vec2(g.picture_mm.x / (g.picture_mm.y * 4.0 / 3.0), 1.0);
    float r2 = dot(c * unit, c * unit) / dot(unit, unit);
    // The row's shares of its four scanlines, each at s = L^(2/3) = 0, 1/2 and 1 (the table's channels),
    // from the table's column for this focus loss.
    float column = (0.5 + r2 * (LUT_COLUMNS - 1.0)) / (4.0 * LUT_COLUMNS);
    int first = first_line(gl_FragCoord.y);
    int last = int(g.lines) - 1;
    vec3 acc = vec3(0.0);
    for (int i = 0; i < 4; i++) {
        vec3 w = texture(lut, vec2(column + 0.25 * float(i), p.y)).rgb;
        // u cubed is the line's light here, u squared the s its spot grows with; the share at s is the
        // quadratic through the three tabulated ones.
        vec3 u = texelFetch(video, ivec2(px.x, clamp(first + i, 0, last)), 0).rgb;
        vec3 s = u * u;
        acc += (w.r + s * ((4.0 * w.g - 3.0 * w.r - w.b) + s * (2.0 * w.r - 4.0 * w.g + 2.0 * w.b))) * s * u;
    }
    // The glow (scatter in the phosphor layer and the glass), this frame's share of the light on the
    // host's refresh, and the corners' loss.
    vec3 light = acc * (g.lut_range * (1.0 - g.glow_energy)) + texture(glow, p * g.glow_uv).rgb * g.glow_energy;
    light *= g.emission * (1.0 - g.vignette * r2);
#ifdef OUTPUT_LIGHT
    field = vec4(sqrt(clamp(light, 0.0, 1.0)), 1.0);
#else
    // In units of the output's peak: SDR white, or the HDR display's peak luminance.
    vec3 lin = vec3(dot(g.p22_to_output[0].xyz, light), dot(g.p22_to_output[1].xyz, light), dot(g.p22_to_output[2].xyz, light));
    lin = max(lin * g.exposure, 0.0);
#ifdef OUTPUT_HDR
    field = vec4(encode(shoulder(lin)), 1.0);
#else
    // The shoulder and the sRGB curve, from their table.
    vec3 at = lin * ((TONE_SIZE - 1.0) / (TONE_SIZE * TONE_MAX)) + 0.5 / TONE_SIZE;
    field = vec4(texture(tone, vec2(at.r, 0.5)).r, texture(tone, vec2(at.g, 0.5)).r, texture(tone, vec2(at.b, 0.5)).r, 1.0);
#endif
#endif
}
