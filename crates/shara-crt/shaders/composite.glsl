// Stages 9 to 12 of docs/crt.md for a tube whose shadow mask or curvature is on: the faceplate in the
// window, for every window pixel. Maps the window into the picture (optional barrel curvature), takes the
// guns' light there from beam_light.frag's field (glow and corner darkening included), applies the shadow
// mask at physical scale (area-averaged over the pixel: mask_lut.frag's table) to each gun, converts P22 light to the output's
// primaries and encodes it with a soft shoulder below the output's peak. Outside the picture: the bezel's
// black. A flat tube without a mask needs none of this per window pixel: beam.frag and show.frag.
// Included by composite.frag (sRGB, eight bits) and composite_hdr.frag (HDR10: the PQ curve), which
// defines OUTPUT_HDR.
layout(set = 1, binding = 0) uniform sampler2D field;
layout(set = 1, binding = 1) uniform sampler2D mask;       // mask_lut.frag, repeating
layout(location = 0) out vec4 color;

#include "encode.glsl"

void main() {
    vec2 q = (gl_FragCoord.xy - g.picture_origin) / g.picture_size;
    if (g.curvature != 0.0) {
        // In units of a 4:3 picture's half-width at this picture's height, as the beam pass measures the
        // glass: a wider tube bends the same per mm.
        vec2 unit = vec2(g.picture_mm.x / (g.picture_mm.y * 4.0 / 3.0), 1.0);
        vec2 e = (q * 2.0 - 1.0) * unit;
        e *= 1.0 + g.curvature * 0.1 * dot(e, e);
        q = (e / unit + 1.0) * 0.5;
    }
    if (any(lessThan(q, vec2(0.0))) || any(greaterThan(q, vec2(1.0)))) {
        color = vec4(0.0, 0.0, 0.0, 1.0);
        return;
    }
    // The field holds the square root of each gun's light (ten bits a gun).
    vec3 light = texture(field, q).rgb;
    light *= light;
    // The mask: a lit dot is brighter than the picture's mean by its share of the pixel over the mask's
    // mean transmission, shown at the mask's strength (a strength of 0 leaves the light as it is).
    light *= (1.0 - g.mask_strength) + texture(mask, q * g.mask_table.xy).rgb * g.mask_table.z;
    // In units of the output's peak: SDR white, or the HDR display's peak luminance.
    vec3 lin = vec3(dot(g.p22_to_output[0].xyz, light), dot(g.p22_to_output[1].xyz, light), dot(g.p22_to_output[2].xyz, light));
    // The shoulder and the curve are worked out here: reading them from the sRGB table (three more taps,
    // as beam.glsl does) was slower on the Raspberry Pi 5 at 3840x2160 (docs/validation.md, 2026-11-15).
    color = vec4(encode(shoulder(max(lin * g.exposure, 0.0))), 1.0);
}
