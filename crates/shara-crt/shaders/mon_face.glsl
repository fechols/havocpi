// The Monitor tier, pass 4, for every window pixel: what the viewer sees (RTGL1's EfCrtMonTube.comp, from
// the faceplate to the mask, and EfCrtMonGlass.comp). It covers:
// - where in the raster the beams are behind this pixel (the geometry table, with breathing and hum);
// - the glass's room light and shading (the glass table);
// - the beams' light there (mon_beam.frag) through the shadow mask's dots;
// - the room light the glass reflects, and the bezel around the tube.
// Included by mon_face.frag (sRGB, eight bits) and mon_face_hdr.frag (HDR10, the PQ curve), which
// defines OUTPUT_HDR. The window is drawn in rectangles sorted by where they lie against the glass's edge
// (monitor_rt.rs `face_regions`): mon_face_inner*.frag define FACE_INNER, the face without the bezel, for
// the pixels inside the glass (most of the window); mon_face_bezel*.frag define FACE_BEZEL, the bezel
// without the picture, for those outside it; the full shader takes the band across the edge.
layout(set = 1, binding = 0) uniform sampler2D field;
layout(set = 1, binding = 1) uniform sampler2D geometry;   // mon_geo.frag
layout(set = 1, binding = 2) uniform sampler2D glow_near;
layout(set = 1, binding = 3) uniform sampler2D glow_wide;
layout(set = 1, binding = 4) uniform sampler2D mask;       // one period of the triads, repeating
layout(set = 1, binding = 5) uniform sampler2D glass;      // mon_glass.frag: room light, shading
layout(set = 1, binding = 6) uniform sampler2D shares;     // mon_beam.frag: each gun's share under the mask
layout(location = 0) out vec4 color;

#ifdef OUTPUT_HDR
#include "pq.glsl"
#endif

// The screen position of a faceplate point.
vec2 project(vec2 q) { return view_scale() * q * VIEW_DISTANCE / (VIEW_DISTANCE + sag(dot(q, q))); }

// The glow's coordinates for a faceplate point outside the raster (the bezel's mirror): the raster as the
// ideal deflection would draw it.
vec2 glow_uv(vec2 q) { return clamp(q / face_half_size() / m.tube.w * 0.5 + 0.5, 0.0, 1.0); }

vec3 encode(vec3 lin) {
#ifdef OUTPUT_HDR
    return pq_encode(lin);
#else
    // The sRGB curve without its linear toe, which changes only the lowest two codes (under the dither).
    return max(1.055 * pow(clamp(lin, 0.0, 1.0), vec3(1.0 / 2.4)) - 0.055, 0.0);
#endif
}

void main() {
    vec2 screen = screen_of(gl_FragCoord.xy);
    vec4 table = texture(geometry, gl_FragCoord.xy / m.span.zw);
    vec2 q = q_reference(screen) + table.zw;
    float pixels_per_unit = m.misc.x;
#ifdef FACE_INNER
    // The draw covers only a rectangle inside the glass (monitor_rt.rs `inner_rect`): no edge here.
    const float sd_pix = -2.0;
    const float sd = -1.0;
#else
    float sd = face_sd(q);
    float sd_pix = sd * pixels_per_unit;
#endif
    vec3 face = vec3(0.0);
#if defined(FACE_BEZEL)
    if (false)
#elif !defined(FACE_INNER)
    if (sd_pix < 1.0)
#endif
    {
        vec2 u = u_reference(screen) + table.xy;
        vec2 st = u / m.span.x * 0.5 + 0.5;
        vec3 light = texture(field, st).rgb;
        vec3 share = texture(shares, st).rgb;
        // The shadow mask: the dots averaged over this pixel, a lit dot brighter than the mean by its
        // share of the screen. (The glass point stands in for the phosphor point: the two differ by a
        // smooth shift, which moves the lattice but not its look.)
        vec2 mm = q * pixels_per_unit / m.spot.z;
        vec3 dots = texture(mask, vec2(mm.x, mm.y * 0.57735027)).rgb / DOT_COVERAGE;
        vec3 transmission = mix(vec3(1.0), dots, m.spot.y);
        vec4 g = texture(glass, gl_FragCoord.xy / m.span.zw);
        face = light * (1.0 + share * (transmission - 1.0)) * g.a + g.rgb;
    }

#ifdef FACE_INNER
    vec3 lin = max(face, 0.0);
#else
    vec3 bezel = vec3(0.0);
    if (sd_pix > -1.0) {
        float sdp = max(sd, 0.0);
        // The direction away from the tube face.
        vec2 e = vec2(0.002, 0.0);
        vec2 grad = vec2(face_sd(q + e.xy) - face_sd(q - e.xy), face_sd(q + e.yx) - face_sd(q - e.yx));
        grad = normalize(grad + vec2(1e-6));
        // The picture lights the bezel: what lies on the other side of the edge.
        vec2 q_edge = q - grad * sdp;
        vec2 q_mirror = q_edge - grad * (0.02 + sdp * 0.9);
        vec2 uv = glow_uv(q_mirror);
        vec3 light = mix(texture(glow_near, uv).rgb, texture(glow_wide, uv).rgb, smoothstep(0.0, 0.06, sdp));
        float lip = 0.30 * exp(-sdp / 0.03) + 0.05 * exp(-sdp / 0.15);
        // Room light on dark textured plastic; the lower lip faces up.
        float grain = 0.9 + 0.2 * rand(ivec2(gl_FragCoord.xy), 12345u);
        float shade = 0.75 + 0.25 * grad.y;
        vec3 plastic = vec3(0.0060, 0.0058, 0.0054) * grain * shade * m.out_.z;
        bezel = plastic + light * lip * vec3(0.9, 0.9, 0.95);
        // The gap between the lip and the glass.
        bezel *= smoothstep(0.0, 0.008, sdp) * 0.8 + 0.2;
    }

    vec3 lin = max(mix(face, bezel, smoothstep(-0.5, 0.5, sd_pix)), 0.0);
#endif
#ifdef OUTPUT_HDR
    lin = vec3(dot(m.to_output[0].xyz, lin), dot(m.to_output[1].xyz, lin), dot(m.to_output[2].xyz, lin));
#endif
    lin *= m.out_.w;
    // Dither half a code step (interleaved gradient noise, turned each frame), so the glow and the room
    // light do not band.
#ifdef OUTPUT_HDR
    const float steps = 1023.0;
#else
    const float steps = 255.0;
#endif
    vec2 p = gl_FragCoord.xy + float(m.seed.x & 63u) * vec2(5.588238, 5.588238);
    float n = fract(52.982919 * fract(dot(p, vec2(0.06711056, 0.00583715))));
    color = vec4(encode(lin) + (n - 0.5) * (2.0 * m.misc.z / steps), 1.0);
}
