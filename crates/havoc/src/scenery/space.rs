//! Small orbital environments. Only visible hazards are actors; these distant
//! structures stay outside the player's flight corridor.
use super::{Decoration, SceneSink};
use crate::Vec3;

static STARS: [[f32; 2]; 10] = [
    [-2730.0, 1680.0],
    [-2160.0, -420.0],
    [-1560.0, 1960.0],
    [-790.0, 1130.0],
    [-240.0, -1310.0],
    [440.0, 1820.0],
    [1190.0, 630.0],
    [1740.0, -1160.0],
    [2320.0, 1510.0],
    [2860.0, 190.0],
];
/// The gate's octagon, in 256ths of its radius.
static RING: [[f32; 2]; 8] = [
    [0.0, 256.0],
    [181.0, 181.0],
    [256.0, 0.0],
    [181.0, -181.0],
    [0.0, -256.0],
    [-181.0, -181.0],
    [-256.0, 0.0],
    [-181.0, 181.0],
];

#[inline(never)]
fn stars(sink: &mut SceneSink<'_>) {
    for [x, y] in STARS {
        sink.triangle(
            Vec3::new(x, y, 3000.0),
            Vec3::new(x, y + 45.0, 3000.0),
            Vec3::new(x + 45.0, y, 3000.0),
            1,
            crate::game::STATIC_SKY,
        );
    }
}

#[inline(never)]
fn quad(sink: &mut SceneSink<'_>, p: [Vec3; 4], color: u8) {
    sink.triangle(p[0], p[1], p[2], color, 0);
    sink.triangle(p[0], p[2], p[3], color, 0);
}

/// A physical thin panel has separate front and back surfaces. Both use the
/// ordinary one-sided renderer; there is no material or renderer exemption.
#[inline(never)]
fn panel(sink: &mut SceneSink<'_>, p: [Vec3; 4], color: u8) {
    let back = [p[0], p[3], p[2], p[1]];
    quad(sink, p, color);
    quad(sink, back, color);
}

/// Author the exposed upper surface of a deck or mirrored floor strip.
#[inline(always)]
fn deck(sink: &mut SceneSink<'_>, p: [Vec3; 4], color: u8, flags: u8) {
    let points = if p[0].x < p[1].x {
        [p[0], p[3], p[2], p[1]]
    } else {
        p
    };
    sink.triangle(points[0], points[1], points[2], color, flags);
    sink.triangle(points[0], points[2], points[3], color, flags);
}

/// During a crossing both environments travel completely below the viewport.
/// The common starfield remains, so changing the scene at its midpoint is
/// visually exact.
#[inline(never)]
fn drop(context: &Decoration) -> f32 {
    if context.elapsed >= 399.0 {
        0.0
    } else {
        // Sinking for the first half of the crossing, rising for the second.
        context.elapsed.min(400.0 - context.elapsed) * 32.0
    }
}

/// The scene's rail clock: through the second half of a crossing, the
/// incoming scene's, counting up to zero at its start.
#[inline(never)]
fn clock(context: &Decoration) -> f32 {
    if context.elapsed >= 200.0 && context.elapsed < 400.0 {
        context.elapsed - 400.0
    } else {
        context.scene_ticks
    }
}

/// The depth of something that repeats every `period` rail units, eight
/// world units a rail unit closer each unit: `period` rail units away at its
/// phase zero.
#[inline(always)]
fn cycle(ticks: f32, period: f32) -> f32 {
    ticks.rem_euclid(period) * 8.0
}

/// Which `period`-unit stretch of the rail `ticks` is in.
#[inline(always)]
fn stretch(ticks: f32, period: f32) -> i64 {
    (ticks / period).floor() as i64
}

const fn body_points<const N: usize>(mut points: [[f32; 2]; N], radius: f32) -> [[f32; 2]; N] {
    let mut i = 0;
    while i < N {
        points[i][0] = points[i][0] * radius / 128.0;
        points[i][1] = points[i][1] * radius / 128.0;
        i += 1;
    }
    points
}

const PLANET_POINTS: [[f32; 2]; 21] = body_points(
    [
        [0.0, 128.0],
        [64.0, 111.0],
        [111.0, 64.0],
        [128.0, 0.0],
        [111.0, -64.0],
        [64.0, -111.0],
        [0.0, -128.0],
        [-64.0, -111.0],
        [-111.0, -64.0],
        [-128.0, 0.0],
        [-111.0, 64.0],
        [-64.0, 111.0],
        [-38.0, 0.0],
        // Land traced from the Asteroid Belt painting (t12_flat): a broad
        // continent across the upper disc and a second mass on the left.
        [-40.0, 95.0],
        [55.0, 85.0],
        [70.0, 25.0],
        [-20.0, 35.0],
        [-100.0, 30.0],
        [-50.0, 20.0],
        [-45.0, -25.0],
        [-95.0, -35.0],
    ],
    900.0,
);

const PLANET_FACES: [[u8; 4]; 16] = [
    [12, 0, 1, 14],
    [12, 1, 2, 14],
    [12, 2, 3, 14],
    [12, 3, 4, 14],
    [12, 4, 5, 14],
    [12, 5, 6, 14],
    [12, 6, 7, 6],
    [12, 7, 8, 6],
    [12, 8, 9, 6],
    [12, 9, 10, 6],
    [12, 10, 11, 6],
    [12, 11, 0, 6],
    [13, 14, 15, 5],
    [13, 15, 16, 5],
    [17, 18, 19, 5],
    [17, 19, 20, 5],
];

const MOON_POINTS: [[f32; 2]; 25] = body_points(
    [
        [0.0, 128.0],
        [64.0, 111.0],
        [111.0, 64.0],
        [128.0, 0.0],
        [111.0, -64.0],
        [64.0, -111.0],
        [0.0, -128.0],
        [-64.0, -111.0],
        [-111.0, -64.0],
        [-128.0, 0.0],
        [-111.0, 64.0],
        [-64.0, 111.0],
        [-38.0, 0.0],
        // Traced from the Shattered Moon painting (t13_flat): a broad crater
        // on the upper right with a bright rim and a charcoal basin.
        [44.0, 64.0],
        [80.0, 62.0],
        [92.0, 46.0],
        [80.0, 24.0],
        [48.0, 22.0],
        [34.0, 42.0],
        // A smaller foreshortened crater low on the shadowed half.
        [-62.0, -30.0],
        [-36.0, -24.0],
        [-24.0, -44.0],
        [-50.0, -52.0],
        // The near-vertical fracture between the poles, leaning right below.
        [-10.0, 30.0],
        [10.0, 10.0],
    ],
    950.0,
);

const MOON_FACES: [[u8; 4]; 20] = [
    [12, 0, 1, 15],
    [12, 1, 2, 15],
    [12, 2, 3, 12],
    [12, 3, 4, 12],
    [12, 4, 5, 12],
    [12, 5, 6, 12],
    [12, 6, 7, 11],
    [12, 7, 8, 11],
    [12, 8, 9, 11],
    [12, 9, 10, 11],
    [12, 10, 11, 12],
    [12, 11, 0, 12],
    [13, 14, 18, 12],
    [14, 15, 18, 11],
    [18, 15, 17, 11],
    [15, 16, 17, 15],
    [19, 20, 22, 12],
    [20, 21, 22, 15],
    [0, 24, 23, 0],
    [23, 24, 6, 0],
];

/// One flat face of a body as the C64 paints it: its corners about the disc's centre, its depth (the
/// markings lie in front of the disc) and colour.
#[derive(Clone, Copy, Debug)]
pub struct BodyFace {
    pub xy: [[f32; 2]; 3],
    pub z: f32,
    pub color: u8,
}

const fn body_faces<const N: usize>(points: &[[f32; 2]], faces: &[[u8; 4]; N]) -> [BodyFace; N] {
    let mut result = [BodyFace {
        xy: [[0.0; 2]; 3],
        z: 0.0,
        color: 0,
    }; N];
    let mut i = 0;
    while i < N {
        let face = faces[i];
        result[i] = BodyFace {
            xy: [
                points[face[0] as usize],
                points[face[1] as usize],
                points[face[2] as usize],
            ],
            // Markings cover the disc; the open fracture covers both layers.
            z: if i < 12 {
                2800.0
            } else if face[3] == 0 {
                2768.0
            } else {
                2784.0
            },
            color: face[3],
        };
        i += 1;
    }
    result
}

static PLANET: [BodyFace; 16] = body_faces(&PLANET_POINTS, &PLANET_FACES);
static MOON: [BodyFace; 20] = body_faces(&MOON_POINTS, &MOON_FACES);

/// A body's painted faces, disc first, then its markings in the order they are painted.
pub fn body_art(body: crate::Body) -> &'static [BodyFace] {
    match body {
        crate::Body::Planet => &PLANET,
        crate::Body::Moon => &MOON,
    }
}

/// A body's disc: its radius and the depth it is painted at.
pub fn body_disc(body: crate::Body) -> (f32, f32) {
    match body {
        crate::Body::Planet => (900.0, 2800.0),
        crate::Body::Moon => (950.0, 2800.0),
    }
}

#[inline(never)]
fn body(sink: &mut SceneSink<'_>, x: f32, y: f32, kind: crate::Body) {
    let (radius, z) = body_disc(kind);
    if sink.backdrop(crate::Backdrop::Body { body: kind, centre: Vec3::new(x, y, z), radius, fade: 0.0 }) {
        return;
    }
    for face in body_art(kind) {
        let p = |corner: usize| {
            let xy = face.xy[corner];
            Vec3::new(x + xy[0], y + xy[1], face.z)
        };
        sink.triangle(p(0), p(1), p(2), face.color, 0);
    }
}

#[inline(never)]
fn planet(sink: &mut SceneSink<'_>, x: f32, y: f32) {
    body(sink, x, y, crate::Body::Planet);
}

/// Scenery rock shape in 1/128ths of its radius, fitted by
/// tools/derive-space-art.py to the asteroid belt's Ludo AI model: a top and
/// bottom point (0, 1) around a six-point ring (2..7). Compile-time only.
const ROCK_SHAPE: [[f32; 3]; 8] = [
    [-68.0, 128.0, -51.0],
    [68.0, -128.0, -29.0],
    [-128.0, 50.0, -48.0],
    [-2.0, -1.0, 120.0],
    [107.0, -27.0, 40.0],
    [128.0, -65.0, -19.0],
    [49.0, -21.0, -122.0],
    [-126.0, 49.0, -51.0],
];

const fn rock_points(radius: f32) -> [Vec3; 8] {
    let mut points = [Vec3::ZERO; 8];
    let mut i = 0;
    while i < 8 {
        let p = ROCK_SHAPE[i];
        points[i] = Vec3::new(p[0] * radius / 128.0, p[1] * radius / 128.0, p[2] * radius / 128.0);
        i += 1;
    }
    points
}

const ROCK_RADII: [f32; 3] = [95.0, 130.0, 170.0];
static ROCKS: [[Vec3; 8]; 3] =
    [rock_points(ROCK_RADII[0]), rock_points(ROCK_RADII[1]), rock_points(ROCK_RADII[2])];

#[inline(never)]
fn rock(sink: &mut SceneSink<'_>, center: Vec3, kind: usize, color: u8) {
    if sink.shadow_enabled() {
        let radius = ROCK_RADII[kind];
        sink.shadow_caster(crate::shadow::Caster {
            center,
            half_x: radius,
            half_z: radius,
            shape: 3,
        });
    }
    let points: [Vec3; 8] = core::array::from_fn(|i| center + ROCKS[kind][i]);
    // Extra edge facets are useful only once a rock spans several pixels.
    // The distant shell keeps the same extremal vertices and shading.
    let ring: &[usize] = if center.z >= 600.0 {
        &[2, 3, 5, 6]
    } else {
        &[2, 3, 4, 5, 6, 7]
    };
    for i in 0..ring.len() {
        let a = ring[i];
        let b = ring[if i + 1 == ring.len() { 0 } else { i + 1 }];
        sink.triangle(
            points[0],
            points[a],
            points[b],
            if a == 6 { 15 } else { color },
            0,
        );
        sink.triangle(
            points[1],
            points[b],
            points[a],
            if a == 7 { 12 } else { 11 },
            0,
        );
    }
}

#[inline(never)]
fn asteroid_debris(sink: &mut SceneSink<'_>, ticks: f32, drop: f32) {
    for i in 0..2 {
        let z = 2000.0 - cycle(ticks + i as f32 * 128.0, 256.0);
        rock(
            sink,
            Vec3::new(if i == 0 { -440.0 } else { 480.0 }, 130.0 - drop, z),
            0,
            9,
        );
    }
}

#[inline(never)]
pub fn scenic_ascent(sink: &mut SceneSink<'_>, context: &Decoration) {
    let tick = context.elapsed;
    // The coast and clouds recede below the cockpit during the climb.
    if tick < 250.0 {
        super::land(sink, context, tick * 24.0);
    }
    if tick >= 100.0 {
        stars(sink);
    }
    if tick >= 250.0 {
        let remaining = if tick >= 399.0 { 0.0 } else { 400.0 - tick };
        let arrival = remaining * remaining / 8.0;
        // Level out at orbital height: the curved planet enters from the left
        // and recedes below the ship, reaching the next scene's exact position.
        planet(sink, -2300.0 - arrival, 650.0 + remaining * 4.0);
        asteroid_debris(sink, tick - 400.0, arrival + context.camera_y);
    }
    // Thin cloud wisps rush downward while passing through the upper atmosphere.
    if (70.0..180.0).contains(&tick) {
        for i in 0..3 {
            let i = i as f32;
            let y = 1800.0 - (tick * 23.0 + i * 370.0).rem_euclid(2048.0);
            let x = -1400.0 + i * 1280.0;
            sink.triangle(
                Vec3::new(x, y, 1700.0),
                Vec3::new(x + 450.0, y - 70.0, 1700.0),
                Vec3::new(x + 100.0, y - 180.0, 1700.0),
                14,
                0,
            );
        }
    }
}

#[inline(never)]
pub fn scenic_asteroid(sink: &mut SceneSink<'_>, context: &Decoration) {
    stars(sink);
    let travel = drop(context);
    planet(sink, -2300.0, 650.0 - travel);
    asteroid_debris(sink, clock(context), travel + context.camera_y);
}

#[inline(never)]
pub fn scenic_moon(sink: &mut SceneSink<'_>, context: &Decoration) {
    stars(sink);
    let travel = drop(context);
    body(sink, 1500.0, 250.0 - travel, crate::Body::Moon);
    let ticks = clock(context);
    for i in 0..3 {
        let z = 2150.0 - cycle(ticks + i as f32 * 85.0, 256.0);
        rock(
            sink,
            Vec3::new(if i & 1 == 0 { -360.0 } else { 430.0 }, -160.0 - travel - context.camera_y, z),
            1,
            15,
        );
    }
}

// Both hull tables share one closed face list and are fitted by
// tools/derive-space-art.py to Ludo AI models of each painting's ships: the
// parked carrier hulls here, the graveyard wrecks in that tail's data.
static HULL_POINTS: [[f32; 3]; 8] = [
    [-20.0, -12.0, -61.0],
    [20.0, -12.0, -61.0],
    [49.0, 46.0, 513.0],
    [-49.0, 46.0, 513.0],
    [91.0, -56.0, 606.0],
    [-91.0, -56.0, 606.0],
    [0.0, -43.0, -97.0],
    [210.0, 96.0, 663.0],
];
static GRAVEYARD_HULL_POINTS: [[f32; 3]; 8] = [
    [-67.0, -3.0, -23.0],
    [67.0, -3.0, -23.0],
    [70.0, 69.0, 582.0],
    [-70.0, 69.0, 582.0],
    [50.0, -69.0, 507.0],
    [-50.0, -69.0, 507.0],
    [0.0, -120.0, -43.0],
    [210.0, 119.0, 732.0],
];
static HULL_FACES: [[u8; 4]; 12] = [
    [0, 3, 2, 0],
    [0, 2, 1, 0],
    [0, 6, 5, 1],
    [0, 5, 3, 1],
    [1, 2, 4, 1],
    [1, 4, 6, 1],
    [0, 1, 6, 2],
    [6, 4, 5, 1],
    [3, 5, 4, 3],
    [3, 4, 2, 3],
    [3, 2, 7, 4],
    [3, 7, 2, 4],
];

macro_rules! wreck {
    ($name:ident, $points:expr, $palette:expr, $casts_shadow:literal) => {
        #[inline(never)]
        fn $name(sink: &mut SceneSink<'_>, x: f32, y: f32, z: f32) {
            if $casts_shadow && sink.shadow_enabled() {
                sink.shadow_caster(crate::shadow::Caster {
                    center: Vec3::new(x + 55.0, y + 10.0, z + 335.0),
                    half_x: 155.0,
                    half_z: 435.0,
                    shape: 2,
                });
            }
            for face in HULL_FACES {
                let points: [Vec3; 3] = core::array::from_fn(|corner| {
                    let p = $points[face[corner] as usize];
                    Vec3::new(x + p[0], y + p[1], z + p[2])
                });
                let color = $palette[face[3] as usize];
                sink.triangle(points[0], points[1], points[2], color, 0);
            }
        }
    };
}
// Parked carrier hulls sit outside the flight deck, with no surface below them.
wreck!(hull, HULL_POINTS, [15, 14, 2, 12, 12], false);
wreck!(graveyard_hull, GRAVEYARD_HULL_POINTS, [15, 12, 8, 14, 15], true);

#[inline(never)]
pub fn scenic_graveyard(sink: &mut SceneSink<'_>, context: &Decoration) {
    stars(sink);
    let travel = drop(context) + context.camera_y;
    let ticks = clock(context);
    let phase = cycle(ticks, 128.0);
    for i in 0..3 {
        let z = 52.0 + i as f32 * 1024.0 - phase;
        if z + 770.0 >= crate::render::NEAR {
            let x = if (stretch(ticks, 128.0) + i) & 1 == 0 { -470.0 } else { 490.0 };
            graveyard_hull(sink, x, 70.0 - travel, z);
        }
    }
    rock(sink, Vec3::new(900.0, 750.0 - travel, 2400.0), 2, 11);
}

#[inline(never)]
pub fn scenic_shipyard(sink: &mut SceneSink<'_>, context: &Decoration) {
    stars(sink);
    let travel = drop(context) + context.camera_y;
    let ticks = clock(context);
    for i in 0..3 {
        let z = 2150.0 - cycle(ticks + i as f32 * 85.0, 256.0);
        if sink.shadow_enabled() {
            sink.shadow_caster(crate::shadow::Caster {
                center: Vec3::new(0.0, 105.0 - travel, z + 120.0),
                half_x: 710.0,
                half_z: 120.0,
                shape: 2,
            });
        }
        for side in [-1.0f32, 1.0] {
            let x = side * 290.0;
            panel(
                sink,
                [
                    Vec3::new(x, -180.0 - travel, z),
                    Vec3::new(x + side * 28.0, -180.0 - travel, z),
                    Vec3::new(x + side * 28.0, 360.0 - travel, z + 30.0),
                    Vec3::new(x, 360.0 - travel, z + 30.0),
                ],
                15,
            );
            // Blue photovoltaic wings project outwards from each gantry.
            panel(
                sink,
                [
                    Vec3::new(x, 110.0 - travel, z + 50.0),
                    Vec3::new(x + side * 420.0, 140.0 - travel, z + 50.0),
                    Vec3::new(x + side * 420.0, 140.0 - travel, z + 240.0),
                    Vec3::new(x, 110.0 - travel, z + 240.0),
                ],
                6,
            );
        }
        panel(
            sink,
            [
                Vec3::new(-290.0, 360.0 - travel, z),
                Vec3::new(290.0, 360.0 - travel, z),
                Vec3::new(290.0, 390.0 - travel, z + 30.0),
                Vec3::new(-290.0, 390.0 - travel, z + 30.0),
            ],
            3,
        );
    }
}

#[inline(never)]
pub fn scenic_carrier(sink: &mut SceneSink<'_>, context: &Decoration) {
    stars(sink);
    let travel = drop(context) + context.camera_y;
    let ticks = clock(context);
    let offset = cycle(ticks, 64.0);
    for i in 0..4 {
        let z = 40.0 + i as f32 * 512.0 - offset;
        let y = -105.0 - travel;
        deck(
            sink,
            [
                Vec3::new(-390.0, y, z),
                Vec3::new(390.0, y, z),
                Vec3::new(390.0, y, z + 512.0),
                Vec3::new(-390.0, y, z + 512.0),
            ],
            if (stretch(ticks, 64.0) + i) & 1 == 0 { 11 } else { 12 },
            crate::EXTERIOR_TERRAIN,
        );
        for side in [-1.0f32, 1.0] {
            let y = -103.0 - travel;
            deck(
                sink,
                [
                    Vec3::new(side * 112.0, y, z),
                    Vec3::new(side * 120.0, y, z),
                    Vec3::new(side * 120.0, y, z + 512.0),
                    Vec3::new(side * 112.0, y, z + 512.0),
                ],
                7,
                crate::EXTERIOR_TERRAIN,
            );
        }
    }
    // Keep an additional near row until its entire hull passes the camera.
    // Alternating sides follow the world row when the 128-unit window advances.
    // Keep their inward hull tips clear of the Dreadnought's +/-330 nacelles.
    let phase = cycle(ticks, 128.0);
    for i in 0..3 {
        let z = 52.0 + i as f32 * 1024.0 - phase;
        if z + 770.0 >= crate::render::NEAR {
            let x = if (stretch(ticks, 128.0) + i) & 1 == 0 { -600.0 } else { 600.0 };
            hull(sink, x, -40.0 - travel, z);
        }
    }
}

#[inline(never)]
fn gate_point(v: [f32; 2], radius: f32, travel: f32) -> Vec3 {
    Vec3::new(v[0] * radius / 256.0, v[1] * radius / 256.0 + 100.0 - travel, 2300.0)
}

#[inline(never)]
pub fn scenic_gate(sink: &mut SceneSink<'_>, context: &Decoration) {
    stars(sink);
    let travel = drop(context) + context.camera_y;
    for i in 0..8usize {
        let a = RING[i];
        let b = RING[(i + 1) & 7];
        quad(
            sink,
            [
                gate_point(a, 920.0, travel),
                gate_point(b, 920.0, travel),
                gate_point(b, 720.0, travel),
                gate_point(a, 720.0, travel),
            ],
            if i & 1 == 0 { 14 } else { 1 },
        );
    }
    // Twin power conduits lead toward the separate, destructible gate boss.
    for side in [-1.0f32, 1.0] {
        deck(
            sink,
            [
                Vec3::new(side * 300.0, -180.0 - travel, 120.0),
                Vec3::new(side * 340.0, -180.0 - travel, 120.0),
                Vec3::new(side * 600.0, -400.0 - travel, 2300.0),
                Vec3::new(side * 550.0, -400.0 - travel, 2300.0),
            ],
            3,
            0,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::GeometrySink;
    use std::{collections::BTreeMap, vec::Vec};

    #[derive(Default)]
    struct Capture(Vec<([Vec3; 3], u8, u8)>);
    impl GeometrySink for Capture {
        fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, color: u8, flags: u8) {
            self.0.push(([a, b, c], color, flags));
        }
    }

    #[test]
    fn stationary_stars_are_white_sky_ink() {
        let mut scene = Capture::default();
        stars(&mut scene);
        assert_eq!(scene.0.len(), 10);
        assert!(scene
            .0
            .iter()
            .all(|&(_, color, flags)| color == 1 && flags == crate::game::STATIC_SKY));
        assert_eq!(crate::render::PALETTE_RGB[1], [255; 3]);
    }

    #[test]
    fn detailed_bodies_face_the_camera_and_keep_their_surface_palettes() {
        for moon in [false, true] {
            let mut scene = Capture::default();
            if moon {
                body(&mut scene, 1500.0, 250.0, crate::Body::Moon);
            } else {
                planet(&mut scene, -2300.0, 650.0);
            }
            assert!(scene.0.len() <= 24);
            let mut colors = std::collections::BTreeSet::new();
            for (p, color, flags) in scene.0 {
                let q = p.map(|p| [f64::from(p.x), f64::from(p.y)]);
                let cross = (q[1][0] - q[0][0]) * (q[2][1] - q[0][1]) - (q[1][1] - q[0][1]) * (q[2][0] - q[0][0]);
                assert!(cross < 0.0, "body facet must survive backface culling: {p:?}");
                assert_eq!(flags, 0);
                colors.insert(color);
            }
            assert_eq!(
                colors,
                if moon {
                    [0, 11, 12, 15].into_iter().collect()
                } else {
                    [5, 6, 14].into_iter().collect()
                }
            );
        }
    }

    #[test]
    fn irregular_scenery_rocks_are_closed_outward_shells_with_gray_facets() {
        for (kind, z) in (0..3).flat_map(|kind| [0.0, 599.0, 599.5, 600.0, 1600.0].map(|z| (kind, z))) {
            let mut scene = Capture::default();
            rock(
                &mut scene,
                Vec3 {
                    z,
                    ..Vec3::default()
                },
                kind,
                12,
            );
            assert_eq!(scene.0.len(), if z >= 600.0 { 8 } else { 12 });
            let mut edges = BTreeMap::new();
            for (p, color, _) in scene.0 {
                assert!([11, 12, 15].contains(&color));
                // Rock vertices are fractional: test the normal in f64 and
                // match shared edges by exact coordinates.
                let v = p.map(|p| [f64::from(p.x), f64::from(p.y), f64::from(p.z - z)]);
                let key = |v: [f64; 3]| v.map(|c| (c + 0.0).to_bits());
                let a = core::array::from_fn::<_, 3, _>(|i| v[1][i] - v[0][i]);
                let b = core::array::from_fn::<_, 3, _>(|i| v[2][i] - v[0][i]);
                let n = [
                    a[1] * b[2] - a[2] * b[1],
                    a[2] * b[0] - a[0] * b[2],
                    a[0] * b[1] - a[1] * b[0],
                ];
                assert!((0..3).map(|i| n[i] * v[0][i]).sum::<f64>() > 0.0);
                for i in 0..3 {
                    *edges.entry((key(v[i]), key(v[(i + 1) % 3]))).or_insert(0) += 1;
                }
            }
            for (&(a, b), &count) in &edges {
                assert_eq!(count, 1);
                assert_eq!(edges.get(&(b, a)), Some(&1));
            }
        }
    }
}
