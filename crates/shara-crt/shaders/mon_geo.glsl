// The Monitor tier's tube geometry (RTGL1's crt_geom and crt_raster): which point of the glass and of the
// phosphor layer shows at a screen position, and where the raster is there. mon_geo.frag tabulates it
// at an eighth of the window's resolution, since it is smooth. The bezel pass uses `project`.

struct Geom {
    vec2 q;          // lateral position on the outer glass surface
    vec2 q_phosphor; // on the phosphor layer, seen through the glass
};

// `screen`: the window position in picture half-heights from the picture's centre.
Geom geom(vec2 screen) {
    Geom g;
    const float D = VIEW_DISTANCE;
    float c = curvature();
    vec3 eye = vec3(0.0, 0.0, -D);
    vec3 dir = vec3(screen / view_scale(), D);
    // The sphere c |X|^2 - 2 X.z = 0. A ray that passes it continues on the tangent plane (the bezel).
    float A = c * dot(dir, dir);
    float B = -2.0 * D * (c * D + 1.0);
    float C = c * D * D + 2.0 * D;
    float disc = B * B - 4.0 * A * C;
    float t = disc > 0.0 ? 2.0 * C / (-B + sqrt(disc)) : 1.0;
    vec3 P = eye + dir * t;
    vec3 view = normalize(dir);
    vec3 normal = normalize(c * P - vec3(0.0, 0.0, 1.0));
    g.q = P.xy;
    // Refraction into the glass, down to the phosphor layer.
    vec3 r = refract(view, normal, 1.0 / GLASS_IOR);
    float len = GLASS_THICKNESS / max(dot(r, -normal), 0.05);
    g.q_phosphor = (P + r * len).xy;
    return g;
}

// The yoke current that lands the beam at q. In a uniform field the sine of the deflection angle goes
// with the current, so equal steps land further apart toward the edges.
vec2 deflection(vec2 q) {
    float z = sag(dot(q, q));
    vec2 t = q / (THROW - z);
    return t * inversesqrt(1.0 + dot(t, t));
}

// A point of the phosphor layer to raster coordinates. The table is made every frame, so it includes
// breathing and the hum's wobble.
vec2 raster(vec2 q) {
    vec2 half_size = face_half_size();
    vec2 edge = m.edge.xy;
    vec2 n_raw = deflection(q) / edge;                                          // no correction at all
    vec2 n_axis = vec2(deflection(vec2(q.x, 0.0)).x, deflection(vec2(0.0, q.y)).y) / edge;   // S-linearity only
    vec2 n_ideal = q / half_size;
    vec2 u = n_ideal + m.raster.y * (n_axis - n_ideal) + m.raster.x * (n_raw - n_axis);
    // The high voltage sags with the beam current: the beam gets easier to deflect.
    u /= m.raster.w;
    // Keystone, trapezoid, bow.
    float k = m.raster.z;
    u.x *= 1.0 + k * u.y;
    u.y *= 1.0 + 0.5 * k * u.x;
    u.x += 0.5 * k * (u.y * u.y - 0.33);
    // Tilt (the yoke turned) and a little parallelogram.
    vec2 p = u * half_size;
    p = vec2(m.yoke.x * p.x - m.yoke.y * p.y, m.yoke.y * p.x + m.yoke.x * p.y);
    p.x += 0.6 * m.yoke.z * p.y;
    u = p / half_size;
    // Mains hum: a slow horizontal wobble.
    u.x += 0.12 * m.yoke.w * sin(6.2831853 * (0.5 * u.y + 0.31 * m.edge.w));
    return u;
}

// The room seen in the glass: dim walls, the same all round. (IMPACT HD's has a window up and to the
// left as well: a bright patch on the screen that is nobody's own room, taken out here.)
vec3 room(vec3 dir) {
    return vec3(0.012);
}

// The references the table stores its values against: the glass point and the raster position a flat,
// ideal tube would show at `screen`. The differences are small, so half floats hold them exactly enough.
vec2 q_reference(vec2 screen) { return screen / view_scale(); }
vec2 u_reference(vec2 screen) { return q_reference(screen) / face_half_size() / m.tube.w; }

// The window position (pixels) to the screen position.
vec2 screen_of(vec2 frag) { return (frag - (m.picture.xy + 0.5 * m.picture.zw)) / (0.5 * m.picture.w); }
