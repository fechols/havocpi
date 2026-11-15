// SMPTE ST 2084, the PQ curve of HDR10: `l` is luminance in units of 10000 nits.
vec3 pq_encode(vec3 l) {
    vec3 p = pow(clamp(l, 0.0, 1.0), vec3(0.1593017578125));
    return pow((0.8359375 + 18.8515625 * p) / (1.0 + 18.6875 * p), vec3(78.84375));
}
