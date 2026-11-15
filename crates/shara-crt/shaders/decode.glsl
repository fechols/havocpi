// Stages 1, 2 and 6 of docs/crt.md, along the scanline: the card's frame as the DAC puts it on the wire
// (each scan pixel one clock), the analog video path (a Gaussian along the line: the amplifier's rise
// time and the spot's width), each gun's landing beside green (misconvergence) and the tube's
// electro-optical transfer. One output pixel per column of the beam pass and per scanline: the signal is
// reconstructed at exactly the column's position, for each gun at its own.
// Included by decode.frag and decode_wide.frag, which set RADIUS: the scan pixels taken each side of the
// nearest one, a fixed count (V3D runs it faster than a loop whose length it does not know).
// Output: the cube root of each gun's light (1.0 = peak), which ten bits hold evenly; the beam pass cubes
// it, and its square is the two-thirds power the spot's bloom grows with.
layout(set = 1, binding = 0) uniform sampler2D card;
layout(location = 0) out vec4 video;

void main() {
    float along = gl_FragCoord.x / g.field_size.x;       // 0..1 across the picture
    float xs = along * g.scan.x;                         // in scan pixels
    float conv_px = (g.convergence_mm.x + g.convergence_mm.y * (along * 2.0 - 1.0)) * g.scan.x / g.picture_mm.x;
    int last = int(g.scan.x) - 1;
    int k0 = clamp(int(floor(xs)), 0, last);
    int y = int(gl_FragCoord.y);
    // Each gun's distance from the centre of scan pixel k0 (red lands left of green, blue right).
    vec3 t = vec3(xs - conv_px, xs, xs + conv_px) - (float(k0) + 0.5);
    // The weight of scan pixel k0 + j is exp(-(j - t)^2 / 2 sigma^2); without the factor common to all j
    // (the sum is normalised) it is q^(j^2) * e^j with q = exp(-1 / 2 sigma^2) and e = exp(t / sigma^2),
    // built up by multiplication. Below 0.2 scan pixels e would overflow; the line is that sharp anyway.
    float sigma = max(g.amp_sigma_px, 0.2);
    float inv = 1.0 / (sigma * sigma);
    float q = exp(-0.5 * inv);
    vec3 e = exp(t * inv);
    vec3 e_inv = 1.0 / e;
    vec3 acc = texelFetch(card, ivec2(k0, y), 0).rgb;
    vec3 wsum = vec3(1.0);
    float gauss = 1.0;   // q^(j^2)
    float step_q = q;    // q^(2j - 1)
    vec3 right = vec3(1.0);
    vec3 left = vec3(1.0);
    for (int j = 1; j <= RADIUS; j++) {
        gauss *= step_q;
        step_q *= q * q;
        right *= e;
        left *= e_inv;
        vec3 wr = gauss * right;
        vec3 wl = gauss * left;
        acc += wr * texelFetch(card, ivec2(min(k0 + j, last), y), 0).rgb + wl * texelFetch(card, ivec2(max(k0 - j, 0), y), 0).rgb;
        wsum += wr + wl;
    }
    vec3 v = clamp(acc / wsum * g.contrast + g.brightness, 0.0, 1.0);
    video = vec4(pow(v, vec3(g.gamma / 3.0)), 1.0);
}
