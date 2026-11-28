// The Monitor tier, pass 3: the beams in raster space, as wide as the signal and as tall as the picture,
// reaching a little past the raster (`m.span.x`) so the halation shows in the black border around it.
// For each gun, this pass works out how much of the beam lands here from the nearest lines:
// - a Gaussian spot that grows with the current and toward the corners;
// - misconvergence, which moves red and blue to opposite sides of green;
// - the same energy spread evenly, and the fit between the two.
// The display shows at most `headroom` times the average white. Where the dots' and scanlines' crests
// would not fit, their contrast is lowered instead of clipping them.
// Outputs: the light without the mask (flat part + crest + halation), and each gun's share of it that the
// mask modulates (the crest), so the face's light is light x (1 + share (mask - 1)).
layout(set = 1, binding = 0) uniform sampler2D spot;       // mon_spot.frag: the roots of the currents
layout(set = 1, binding = 1) uniform sampler2D halation;   // mon_combine.frag
layout(location = 0) out vec4 field;
layout(location = 1) out vec4 share;

void main() {
    vec2 st_field = gl_FragCoord.xy / vec2(m.misc.w, m.frame.w);
    vec2 u = (st_field * 2.0 - 1.0) * m.span.x;
    vec2 st = u * 0.5 + 0.5;
    float lines = m.frame.y;
    float corner_r2 = 0.5 * dot(u, u);
#ifdef CONVERGED
    const vec2 c = vec2(0.0);
#else
    vec2 c = convergence(u);
#endif
    // Each gun's position in lines.
    vec3 vline = ((u.y + vec3(c.y, 0.3 * c.x, -c.y)) * 0.5 + 0.5) * lines;
    // The three lines around green's (a fourth cost 0.9 ms a frame on the Raspberry Pi 5 for tails under
    // a thousandth of the light).
#ifdef BEAM_TWO_LINES
    // The two lines the beam is between: with the guns converged, a third is at least a line away
    // (under a fiftieth of the light at the brightest, nothing of the even spread).
    const int LINES = 2;
    float first = floor(vline.y - 0.5);
#else
    const int LINES = 3;
    float first = floor(vline.y) - 1.0;
#endif
    float edge = 1.5 * m.span.x / m.misc.w;  // a texel and a half
    float blank = smoothstep(0.0, edge, st.x) * smoothstep(0.0, edge, 1.0 - st.x);
    float k = m.spot.x * SPOT_SIGMA * (1.0 + SPOT_DEFOCUS * corner_r2);
    // The three lines' roots first, every fetch issued before any is used (the sampler clamps; a line
    // outside the field weighs nothing): V3D then waits for their latency once, not three times.
    vec3 r[LINES];
    [[unroll]] for (int l = 0; l < LINES; l++) {
        float line = first + float(l);
        r[l] = texture(spot, vec2(st.x, (line + 0.5) / lines)).rgb * (float(line >= 0.0) * float(line <= lines - 1.0));
    }
    vec3 full = vec3(0.0);
    vec3 flat_ = vec3(0.0);
    // One gun at a time, in scalars (16 fewer instructions on V3D than in vec3s: 0.2 ms a frame).
    [[unroll]] for (int g = 0; g < 3; g++) {
        float fg = 0.0;
        float lg = 0.0;
        [[unroll]] for (int l = 0; l < LINES; l++) {
            float rr = r[l][g];
            float d = vline[g] - (first + float(l) + 0.5);
            float inv = 1.0 / (k + k * SPOT_BLOOM * rr);
            fg += rr * rr * inv * exp2(d * d * inv * inv * -0.72134752);
            lg += rr * rr * max(1.0 - abs(d), 0.0);
        }
        full[g] = fg * 0.39894228;
        flat_[g] = lg;
    }
    vec3 fit = clamp((m.out_.x / max(flat_, vec3(1e-4)) - 1.0) / max(m.out_.y - 1.0, 1e-3), 0.0, 1.0);
    vec3 crest = full * fit * blank;
    vec3 light = flat_ * (1.0 - fit) * blank + crest;
    vec3 glow = m.spot.w * texture(halation, clamp(st, 0.0, 1.0)).rgb;
    field = vec4(to_small_float(light + glow), 1.0);
    share = vec4(crest / max(light + glow, vec3(1e-6)), 1.0);
}
