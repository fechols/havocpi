// The Monitor tier's tube: RayTracedGL1's CRT monitor (EfCrtMonCommon.inl, EfCrtMonTube.comp), shared by
// its passes. Lengths are in tube face half-heights: the faceplate is a sphere touching z = 0 at the
// centre, the viewer is on the axis at z = -VIEW_DISTANCE, the deflection centre at z = +THROW. Raster
// coordinates `u` run -1..1 over the picture the card scans out (line 0 at the top).

const float VIEW_DISTANCE   = 5.5;
const float THROW           = 2.2;
const float GLASS_THICKNESS = 0.09;
const float GLASS_IOR       = 1.5;
const float CORNER_RADIUS   = 0.07;

// The beam's spot sigma at low current, in lines; its growth at full current and in the corners.
const float SPOT_SIGMA   = 0.24;
const float SPOT_BLOOM   = 0.45;
const float SPOT_DEFOCUS = 0.35;
// The phosphor dots: radius in triad pitches, and the share of the screen one colour's dots cover.
const float DOT_RADIUS   = 0.25;
const float DOT_COVERAGE = 3.14159265 * DOT_RADIUS * DOT_RADIUS / 0.8660254;

float curvature() { return m.tube.x; }
vec2 face_half_size() { return vec2(m.tube.y, 1.0); }
float view_scale() { return m.tube.z; }

uint hash(uint x) {
    x ^= x >> 16;
    x *= 0x7feb352du;
    x ^= x >> 15;
    x *= 0x846ca68bu;
    x ^= x >> 16;
    return x;
}

// [0..1)
float rand(ivec2 pix, uint salt) {
    uint h = hash(uint(pix.x) + hash(uint(pix.y) + hash(salt)));
    return float(h >> 8) * (1.0 / 16777216.0);
}

// The faceplate's depth at lateral distance sqrt(r2) from the axis (stable as the curvature goes to 0).
float sag(float r2) {
    float c = curvature();
    return c * r2 / (1.0 + sqrt(max(1.0 - c * c * r2, 0.0)));
}

float sd_round_rect(vec2 q, vec2 half_size, float radius) {
    vec2 d = abs(q) - half_size + radius;
    return length(max(d, vec2(0.0))) + min(max(d.x, d.y), 0.0) - radius;
}

// A positive value rounded to the nearest a B10G11R11 float holds (six mantissa bits in red and green, five
// in blue), for the targets in that format: the store then has nothing to round, and GPUs that round
// toward zero do not darken the picture (by about 1% over the signal and the spot).
vec3 to_small_float(vec3 x) {
    uvec3 bits = floatBitsToUint(max(x, vec3(0.0)));
    const uvec3 drop = uvec3(17u, 17u, 18u);
    bits = (bits + (uvec3(1u) << (drop - 1u))) & ~((uvec3(1u) << drop) - 1u);
    return uintBitsToFloat(bits);
}

// The signed distance to the edge of the tube face, negative inside.
float face_sd(vec2 q) { return sd_round_rect(q, face_half_size(), CORNER_RADIUS); }

// The beam's spot sigma, in lines.
float spot_sigma(float current, float corner_r2) { return m.spot.x * SPOT_SIGMA * (1.0 + SPOT_BLOOM * sqrt(max(current, 0.0))) * (1.0 + SPOT_DEFOCUS * corner_r2); }
vec3 spot_sigma(vec3 current, float corner_r2) { return m.spot.x * SPOT_SIGMA * (1.0 + SPOT_BLOOM * sqrt(max(current, vec3(0.0)))) * (1.0 + SPOT_DEFOCUS * corner_r2); }

// Misconvergence at raster position u: the red gun shows the raster at u + conv, blue at u - conv, green
// at u + 0.3 x conv turned a quarter. A fixed offset and a part growing toward the corners, given in
// lines.
vec2 convergence(vec2 u) {
    float corner_r2 = 0.5 * dot(u, u);
    vec2 dir = vec2(0.35, -0.2) + u * (0.3 + corner_r2);
    return m.edge.z * (2.0 / m.frame.y) * dir / face_half_size();
}
