//! The far backdrop as solid models (`havoc::Backdrop`), drawn in the 3D world with shadows of their
//! own: each peak of a skyline a faceted mountain, the planet and the moon spheres.
//!
//! A model looks exactly as large and stands exactly where the C64 painted its flat counterpart, but
//! farther away: it is scaled about the eye (`PEAK_DISTANCE`, `BODY_DISTANCE`), which leaves every
//! projected point where it was and puts the models well behind everything the game draws (within 3000
//! units). A mountain's two ridges are the painted triangle's sloping edges, so the skyline is the C64's;
//! between them its faces are cragged, so the mountain shadows itself. A crossing blends the painted
//! triangles, and the mountains built on them blend with them. The spheres take their colours from the
//! painted art (the continents, the craters, the moon's fracture); the moon's craters are bowls with
//! rims. Neither is painted dark on one side as the C64 did: the sun does that.
use std::hash::{DefaultHasher, Hash, Hasher};

use havoc::scenery::space::{body_art, body_disc};
use havoc::{Body, Vec3};

/// How much farther away than painted the skyline's mountains stand.
pub const PEAK_DISTANCE: f32 = 8.0;
/// A skyline's peaks (the C64 paints five), and how much farther than the next each stands.
const PEAKS: usize = 5;
const PEAK_SPACING: f32 = 0.1;
/// How much farther away than painted the planet and the moon stand.
pub const BODY_DISTANCE: f32 = 10.0;
/// The bodies' surface colours where no marking is painted (the C64 painted half of each disc darker).
const PLANET_SEA: u8 = 14;
const MOON_GROUND: u8 = 12;
/// Each face of a mountain is a grid this many steps along an edge.
const PEAK_STEPS: usize = 12;
/// The spheres' subdivisions of an icosahedron.
const SPHERE_LEVELS: usize = 4;

/// A backdrop triangle and its palette entry.
pub type Tri = ([[f32; 3]; 3], u8);

/// A piece of the backdrop for one frame: its triangles in its own frame of reference, where that frame
/// lies in camera space, and a key that changes exactly when the triangles do.
pub struct Piece {
    pub local: Vec<Tri>,
    pub offset: [f32; 3],
    pub key: u64,
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] { [a[0] + b[0], a[1] + b[1], a[2] + b[2]] }
fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] { [a[0] - b[0], a[1] - b[1], a[2] - b[2]] }
fn scale(a: [f32; 3], k: f32) -> [f32; 3] { [a[0] * k, a[1] * k, a[2] * k] }
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
fn unit(a: [f32; 3]) -> [f32; 3] { scale(a, 1.0 / dot(a, a).sqrt()) }

fn key_of(values: &[f32], extra: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    for v in values {
        v.to_bits().hash(&mut h);
    }
    extra.hash(&mut h);
    h.finish()
}

/// Crags: a smooth, deterministic bump field over a face's barycentric coordinates, about -1..1.
fn crags(u: f32, v: f32, seed: f32) -> f32 {
    let mut sum = 0.0;
    let mut amplitude = 0.55;
    for k in 0..4 {
        let angle = seed * 1.37 + k as f32 * 2.11;
        let frequency = 1.6 * (1 << k) as f32;
        let phase = seed * 0.73 + k as f32 * 1.9;
        sum += amplitude * (std::f32::consts::TAU * frequency * (u * angle.cos() + v * angle.sin()) + phase).sin();
        amplitude *= 0.5;
    }
    sum
}

/// One peak of a skyline (`havoc::Backdrop::Peak`), the `index`th of the frame: a four-sided mountain
/// whose apex and base corners are the painted triangle's, as deep as half its width, its faces cragged.
pub fn peak(points: [Vec3; 3], color: u8, drift: [f32; 2], index: usize) -> Piece {
    // Where the triangle was laid out, before the sky's drift moved it.
    let shape = points.map(|p| [p.x + drift[0], p.y + drift[1], p.z]);
    let apex = (0..3).max_by(|&a, &b| shape[a][1].total_cmp(&shape[b][1])).unwrap();
    let (mut left, mut right) = (shape[(apex + 1) % 3], shape[(apex + 2) % 3]);
    if left[0] > right[0] {
        std::mem::swap(&mut left, &mut right);
    }
    let a = shape[apex];
    let half = (0.5 * (right[0] - left[0])).max(1.0);
    let depth = 0.35 * half;
    let base = left[1].min(right[1]);
    let middle = 0.5 * (left[0] + right[0]);
    let front = [middle, base, a[2] - depth];
    let back = [middle, base, a[2] + depth];
    let centre = scale(add(add(a, add(left, right)), add(front, back)), 0.2);
    let amplitude = 0.16 * half;
    let mut local = Vec::with_capacity(4 * PEAK_STEPS * PEAK_STEPS);
    for (f, [p1, p2]) in [[left, front], [front, right], [right, back], [back, left]].into_iter().enumerate() {
        let normal = unit(cross(sub(p1, a), sub(p2, a)));
        let outward = dot(normal, sub(scale(add(a, add(p1, p2)), 1.0 / 3.0), centre)) > 0.0;
        let normal = if outward { normal } else { scale(normal, -1.0) };
        let seed = (index * 4 + f) as f32 + 0.5;
        let at = |i: usize, j: usize| {
            let (u, v) = (i as f32 / PEAK_STEPS as f32, j as f32 / PEAK_STEPS as f32);
            let w = 1.0 - u - v;
            // No crag on the face's edges: the ridges stay the painted triangle's, and faces meet.
            let edge = (u.min(v).min(w) * 4.0).clamp(0.0, 1.0);
            let lift = amplitude * edge * edge * (3.0 - 2.0 * edge) * crags(u, v, seed);
            add(add(a, add(scale(sub(p1, a), u), scale(sub(p2, a), v))), scale(normal, lift))
        };
        let mut push = |x: [f32; 3], y: [f32; 3], z: [f32; 3]| local.push((if outward { [x, y, z] } else { [x, z, y] }, color));
        for i in 0..PEAK_STEPS {
            for j in 0..PEAK_STEPS - i {
                push(at(i, j), at(i + 1, j), at(i, j + 1));
                if i + j + 1 < PEAK_STEPS {
                    push(at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
                }
            }
        }
    }
    // The C64 painted the peaks in order, each over those before: each stands nearer than those before it
    // (scaled about the eye, so its outline stays), so they do not run into one another. The sky's drift
    // moves them alike, so the nearer ones move a little more, as real ones would.
    let k = PEAK_DISTANCE * (1.0 + PEAK_SPACING * (PEAKS - 1).saturating_sub(index) as f32);
    for t in &mut local {
        t.0 = t.0.map(|p| scale(p, k));
    }
    // The shape to a sixteenth of a unit: undoing the drift is not exact in the last bit, and the key must
    // not change with the drift alone.
    let key = key_of(&shape.concat().iter().map(|v| (v * 16.0).round()).collect::<Vec<f32>>(), &[color, index as u8]);
    Piece { local, offset: [-drift[0] * PEAK_DISTANCE, -drift[1] * PEAK_DISTANCE, 0.0], key }
}

/// A unit icosphere: its corners and its faces (wound outward).
fn icosphere(levels: usize) -> (Vec<[f32; 3]>, Vec<[usize; 3]>) {
    let t = (1.0 + 5f32.sqrt()) / 2.0;
    let mut corners: Vec<[f32; 3]> = [[-1.0, t, 0.0], [1.0, t, 0.0], [-1.0, -t, 0.0], [1.0, -t, 0.0], [0.0, -1.0, t], [0.0, 1.0, t], [0.0, -1.0, -t], [0.0, 1.0, -t], [t, 0.0, -1.0], [t, 0.0, 1.0], [-t, 0.0, -1.0], [-t, 0.0, 1.0]].map(unit).to_vec();
    let mut faces: Vec<[usize; 3]> = vec![
        [0, 11, 5], [0, 5, 1], [0, 1, 7], [0, 7, 10], [0, 10, 11], [1, 5, 9], [5, 11, 4], [11, 10, 2], [10, 7, 6], [7, 1, 8],
        [3, 9, 4], [3, 4, 2], [3, 2, 6], [3, 6, 8], [3, 8, 9], [4, 9, 5], [2, 4, 11], [6, 2, 10], [8, 6, 7], [9, 8, 1],
    ];
    for _ in 0..levels {
        let mut middles = std::collections::HashMap::new();
        let mut middle = |a: usize, b: usize, corners: &mut Vec<[f32; 3]>| {
            *middles.entry((a.min(b), a.max(b))).or_insert_with(|| {
                corners.push(unit(scale(add(corners[a], corners[b]), 0.5)));
                corners.len() - 1
            })
        };
        let mut next = Vec::with_capacity(faces.len() * 4);
        for [a, b, c] in faces {
            let (ab, bc, ca) = (middle(a, b, &mut corners), middle(b, c, &mut corners), middle(c, a, &mut corners));
            next.extend([[a, ab, ca], [b, bc, ab], [c, ca, bc], [ab, bc, ca]]);
        }
        faces = next;
    }
    (corners, faces)
}

/// Where a direction from a body's centre meets its painted disc, in the art's units (128 a radius),
/// for the half of the body that faces the eye.
fn disc_point(n: [f32; 3]) -> Option<[f32; 2]> { (n[2] < 0.0).then_some([n[0] * 128.0, n[1] * 128.0]) }

fn inside(q: [f32; 2], t: &[[f32; 2]; 3]) -> bool {
    let side = |a: [f32; 2], b: [f32; 2]| (b[0] - a[0]) * (q[1] - a[1]) - (b[1] - a[1]) * (q[0] - a[0]);
    let (d0, d1, d2) = (side(t[0], t[1]), side(t[1], t[2]), side(t[2], t[0]));
    (d0 >= 0.0 && d1 >= 0.0 && d2 >= 0.0) || (d0 <= 0.0 && d1 <= 0.0 && d2 <= 0.0)
}

/// The painted faces of a body in the art's units (128 a radius), with their colours.
fn art(body: Body) -> Vec<([[f32; 2]; 3], u8)> {
    let (radius, _) = body_disc(body);
    body_art(body).iter().map(|f| (f.xy.map(|p| [p[0] * 128.0 / radius, p[1] * 128.0 / radius]), f.color)).collect()
}

/// A crater of the moon from the painted faces that draw it: its centre and radius in the art's units.
fn crater(faces: &[([[f32; 2]; 3], u8)]) -> ([f32; 2], f32) {
    let corners: Vec<[f32; 2]> = faces.iter().flat_map(|f| f.0).collect();
    let n = corners.len() as f32;
    let c = [corners.iter().map(|p| p[0]).sum::<f32>() / n, corners.iter().map(|p| p[1]).sum::<f32>() / n];
    let r = corners.iter().map(|p| ((p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2)).sqrt()).fold(0.0, f32::max);
    (c, r)
}

/// A crater: its centre and radius in the art's units, and its depth (of the body's radius).
type Crater = ([f32; 2], f32, f32);

/// The radius of the moon's surface in a direction (1 the painted disc's): its two craters are bowls
/// with raised rims, its fracture a groove.
fn moon_radius(n: [f32; 3], craters: &[Crater], fracture: &[[[f32; 2]; 3]]) -> f32 {
    let Some(q) = disc_point(n) else { return 1.0 };
    let mut r = 1.0;
    for &(c, size, depth) in craters {
        let d = ((q[0] - c[0]).powi(2) + (q[1] - c[1]).powi(2)).sqrt() / size;
        if d < 1.0 {
            r -= depth * (1.0 - d * d);
        }
        r += 0.4 * depth * (-((d - 1.0) / 0.22).powi(2)).exp();
    }
    if fracture.iter().any(|t| inside(q, t)) {
        r -= 0.02;
    }
    r
}

/// The planet and the moon as spheres, made once: their faces about a unit centre, coloured.
pub struct Bodies {
    planet: Vec<Tri>,
    moon: Vec<Tri>,
}

impl Bodies {
    pub fn new() -> Bodies { Bodies { planet: Bodies::sphere(Body::Planet), moon: Bodies::sphere(Body::Moon) } }

    fn sphere(body: Body) -> Vec<Tri> {
        let art = art(body);
        // The disc's own faces come first (12 of them); the markings follow, painted in order.
        let markings = &art[12..];
        let (ground, craters, fracture): (u8, Vec<Crater>, Vec<[[f32; 2]; 3]>) = match body {
            Body::Planet => (PLANET_SEA, Vec::new(), Vec::new()),
            Body::Moon => {
                let (big, big_r) = crater(&markings[0..4]);
                let (small, small_r) = crater(&markings[4..6]);
                (MOON_GROUND, vec![(big, big_r, 0.06), (small, small_r, 0.045)], markings[6..].iter().map(|f| f.0).collect())
            }
        };
        let (mut corners, faces) = icosphere(SPHERE_LEVELS);
        for c in &mut corners {
            *c = scale(*c, moon_radius(*c, &craters, &fracture));
        }
        faces
            .iter()
            .map(|&[a, b, c]| {
                let p = [corners[a], corners[b], corners[c]];
                let n = unit(add(add(p[0], p[1]), p[2]));
                let colour = disc_point(n).and_then(|q| markings.iter().rev().find(|m| inside(q, &m.0)).map(|m| m.1)).unwrap_or(ground);
                (p, colour)
            })
            .collect()
    }

    /// The planet or the moon (`havoc::Backdrop::Body`) where its disc is painted, faded by the victory's
    /// clock `fade`. The picture is very wide (about 100 degrees across), and a sphere far off its axis
    /// would look stretched toward its edge; the body is a sphere on the view's axis, as large as the
    /// painted disc, sheared along the ray to where the disc is painted. Moving a point across in
    /// proportion to its depth only moves its picture, so the body's outline is the painted circle.
    pub fn piece(&self, body: Body, centre: Vec3, radius: f32, fade: f32) -> Piece {
        let depth = centre.z * BODY_DISTANCE;
        let t = radius / centre.z;
        let r = depth * t / (1.0 + t * t).sqrt();
        let (a, b) = (centre.x / centre.z, centre.y / centre.z);
        let faces = match body {
            Body::Planet => &self.planet,
            Body::Moon => &self.moon,
        };
        let local = faces
            .iter()
            .map(|&(p, c)| {
                let p = p.map(|q| {
                    let q = scale(q, r);
                    [q[0] + a * q[2], q[1] + b * q[2], q[2]]
                });
                (p, if fade > 0.0 { havoc::victory::fade_color(c, fade) } else { c })
            })
            .collect();
        let key = key_of(&[r, a, b, if fade > 0.0 { fade } else { 0.0 }], &[body as u8]);
        Piece { local, offset: [a * depth, b * depth, depth], key }
    }
}

impl Default for Bodies {
    fn default() -> Self { Bodies::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(p: [f32; 3]) -> [f32; 2] { [p[0] / p[2], p[1] / p[2]] }

    /// A mountain's skyline is the painted triangle's: its apex and its ridges project where the
    /// triangle's corners and edges do, and nothing of it rises above them.
    #[test]
    fn a_mountain_keeps_the_painted_skyline() {
        let v = |x: f32, y: f32| Vec3 { x, y, z: 2350.0 };
        let points = [v(-900.0, -200.0), v(-300.0, 500.0), v(400.0, -260.0)];
        let piece = peak(points, 9, [30.0, -12.0], PEAKS - 1);
        let world: Vec<[f32; 3]> = piece.local.iter().flat_map(|t| t.0).map(|p| add(p, piece.offset)).collect();
        let painted = points.map(|p| project([p.x, p.y, p.z]));
        let top = world.iter().map(|&p| project(p)).fold([0.0f32, f32::MIN], |m, q| if q[1] > m[1] { q } else { m });
        assert!((top[0] - painted[1][0]).abs() < 1e-4 && (top[1] - painted[1][1]).abs() < 1e-4, "{top:?} {:?}", painted[1]);
        // Above each painted edge from the apex, nothing.
        for p in &world {
            let q = project(*p);
            for corner in [painted[0], painted[2]] {
                let between = (q[0] - painted[1][0]) / (corner[0] - painted[1][0]);
                if (0.0..=1.0).contains(&between) {
                    let edge = painted[1][1] + between * (corner[1] - painted[1][1]);
                    assert!(q[1] <= edge + 1e-4, "{p:?} rises above the ridge");
                }
            }
            assert!(p[2] > 3000.0, "behind everything the game draws: {p:?}");
        }
        assert!(piece.local.iter().all(|t| t.1 == 9));
        // An earlier peak stands farther away: the same outline, and the drift moves it a little less.
        let far = peak(points, 9, [30.0, -12.0], 0);
        let top = |p: &Piece| p.local.iter().flat_map(|t| t.0).map(|q| add(q, p.offset)).max_by(|a, b| (a[1] / a[2]).total_cmp(&(b[1] / b[2]))).unwrap();
        let (near_top, far_top) = (top(&piece), top(&far));
        assert!(far_top[2] > near_top[2] * 1.3);
        let shape_x = -300.0 + 30.0;
        let moved = |q: [f32; 3]| q[0] / q[2] - shape_x / 2350.0;
        assert!(moved(far_top).abs() < moved(near_top).abs() && moved(far_top) < 0.0, "{} {}", moved(far_top), moved(near_top));
    }

    /// The same triangle gives the same mountain and the same key; a blended one a different key.
    #[test]
    fn a_mountain_s_key_follows_its_shape_not_its_drift() {
        let v = |x: f32, y: f32| Vec3 { x, y, z: 2350.0 };
        let points = [v(-900.0, -200.0), v(-300.0, 500.0), v(400.0, -260.0)];
        let drifted = points.map(|p| Vec3 { x: p.x - 25.0, y: p.y - 5.0, z: p.z });
        let (a, b) = (peak(points, 9, [0.0; 2], 0), peak(drifted, 9, [25.0, 5.0], 0));
        assert_eq!(a.key, b.key);
        assert_eq!(a.local[17].0, b.local[17].0, "the same in its own frame");
        assert_eq!(b.offset, [-25.0 * PEAK_DISTANCE, -5.0 * PEAK_DISTANCE, 0.0]);
        let moved = [points[0], v(-280.0, 520.0), points[2]];
        assert_ne!(peak(moved, 9, [0.0; 2], 0).key, a.key);
    }

    /// The bodies look as large as their painted discs and as round, are wound outward, and carry the
    /// painted markings on the side that faces the eye.
    #[test]
    fn the_bodies_match_their_painted_discs() {
        let bodies = Bodies::new();
        for (body, centre, markings) in [(Body::Planet, Vec3 { x: -2300.0, y: 650.0, z: 2800.0 }, 5u8), (Body::Moon, Vec3 { x: 1500.0, y: 250.0, z: 2800.0 }, 0)] {
            let (radius, _) = body_disc(body);
            let piece = bodies.piece(body, centre, radius, 0.0);
            assert_eq!(piece.local.len(), 20 << (2 * SPHERE_LEVELS));
            let world: Vec<[f32; 3]> = piece.local.iter().flat_map(|t| t.0).map(|p| add(p, piece.offset)).collect();
            let c = project([centre.x, centre.y, centre.z]);
            let painted = radius / centre.z;
            // Across: perpendicular to the line from the picture's centre through the body's.
            let radial = unit([c[0], c[1], 0.0]);
            let (mut across, mut along) = (0.0f32, 0.0f32);
            for &p in &world {
                let q = project(p);
                let d = [q[0] - c[0], q[1] - c[1]];
                along = along.max((d[0] * radial[0] + d[1] * radial[1]).abs());
                across = across.max((d[1] * radial[0] - d[0] * radial[1]).abs());
            }
            assert!((across / painted - 1.0).abs() < 0.08, "{body:?}: {across} across vs {painted}");
            assert!((along / painted - 1.0).abs() < 0.08, "{body:?}: {along} along vs {painted}");
            assert!(world.iter().all(|p| p[2] > 3000.0), "{body:?} behind everything the game draws");
            assert!(piece.local.iter().any(|t| t.1 == markings), "{body:?} keeps its markings");
            // Wound outward: every face's normal points away from the centre (the local frame's origin).
            assert!(piece.local.iter().all(|(p, _)| dot(cross(sub(p[1], p[0]), sub(p[2], p[0])), add(add(p[0], p[1]), p[2])) > 0.0));
        }
    }
}
