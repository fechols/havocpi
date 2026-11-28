// The Monitor tier, pass 2: each gun's beam along the line.
// - Misconvergence: each gun draws the raster where it lands, red and blue to opposite sides of green
//   (`convergence`), so each takes the signal from its own place.
// - The beam spot's width along the line (RTGL1's three taps), wider in the corners, where the
//   deflection defocuses it.
// Output: the square root of each gun's current. The beam pass needs the root (the spot grows with it)
// and squares it for the current.
layout(set = 1, binding = 0) uniform sampler2D signal;
layout(location = 0) out vec4 root;

void main() {
    vec2 size = vec2(m.frame.z, m.frame.y);
    vec2 uv = gl_FragCoord.xy / size;
    vec2 u = uv * 2.0 - 1.0;
    // The spot's horizontal sigma in scan pixels (one is a line's height), as a share of the line.
    float o = 1.1 * spot_sigma(0.25, 0.5 * dot(u, u)) * 1.2 / m.frame.x;
#ifdef CONVERGED
    // The guns land together: each fetch gives all three.
    vec3 s = 0.478 * texture(signal, uv).rgb + 0.261 * (texture(signal, uv - vec2(o, 0.0)).rgb + texture(signal, uv + vec2(o, 0.0)).rgb);
#else
    // Each gun's shift along the line, as a share of it (the raster spans 2 in u).
    vec2 c = convergence(u);
    vec3 shift = vec3(c.x, -0.3 * c.y, -c.x) * 0.5;
    vec3 s;
    s.r = 0.478 * texture(signal, uv + vec2(shift.r, 0.0)).r + 0.261 * (texture(signal, uv + vec2(shift.r - o, 0.0)).r + texture(signal, uv + vec2(shift.r + o, 0.0)).r);
    s.g = 0.478 * texture(signal, uv + vec2(shift.g, 0.0)).g + 0.261 * (texture(signal, uv + vec2(shift.g - o, 0.0)).g + texture(signal, uv + vec2(shift.g + o, 0.0)).g);
    s.b = 0.478 * texture(signal, uv + vec2(shift.b, 0.0)).b + 0.261 * (texture(signal, uv + vec2(shift.b - o, 0.0)).b + texture(signal, uv + vec2(shift.b + o, 0.0)).b);
#endif
    root = vec4(to_small_float(sqrt(max(s, vec3(0.0)))), 1.0);
}
