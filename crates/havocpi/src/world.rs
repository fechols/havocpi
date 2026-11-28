//! The game's scene as a 3D world for the presenter (`shara_crt::World`): every triangle the game emits, in
//! camera space as it emits them, with the face's outward normal. Nothing is projected, clipped or sorted
//! on the CPU but what is painted on the sky (clouds, stars), which is painted far to near as the C64
//! painted it; the rest is drawn with a depth buffer, and every face casts and receives shadows from one
//! sun. The far backdrop (the skyline's peaks, the planet, the moon) is drawn as solid models
//! (`backdrop`) with a shadow map of its own.
use havoc::projection::Viewport;
use havoc::render::PALETTE_RGB;
use havoc::{Backdrop, GeometrySink, PLAYER_GEOMETRY, STATIC_SKY, Vec3};
use shara_crt::{World, WorldVertex, WorldView};

use crate::backdrop::{self, Bodies, Piece};

/// The direction toward the sun in camera space (the camera never turns: this is the world's sun): to the
/// right (where the C64's art has its light: the planet and the moon are painted dark on their left),
/// about 35 degrees up and a little ahead, so whatever faces left (a mountain's slope, a canyon's wall,
/// the planet's far side) is in its own shadow (the faces keep their flat colours: shadow is all the
/// light does), and shadows fall to the left of their casters and a little toward the camera, where it
/// sees them on the ground.
pub const SUN: [f32; 3] = [0.85, 0.6, 0.1];
/// What a shadowed pixel keeps of its colour.
pub const SHADE: f32 = 0.5;
/// How deep into the picture the cascaded shadows reach.
pub const SHADOW_FAR: f32 = 6000.0;

fn sub(a: Vec3, b: Vec3) -> [f32; 3] { [a.x - b.x, a.y - b.y, a.z - b.z] }

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }

/// A palette entry as a face's colour.
fn rgba(index: u8) -> [u8; 4] {
    let [r, g, b] = PALETTE_RGB[(index & 15) as usize];
    [r, g, b, 255]
}

pub fn normalized(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    [v[0] / l, v[1] / l, v[2] / l]
}

/// A face's outward normal and whether the camera sees its front: the game's faces are wound so that,
/// projected, the front is anticlockwise on the picture (the band rasteriser draws a face whose projected
/// area is positive). In camera space that is `cross(b - a, c - a)` pointing back at the eye.
pub fn face(a: Vec3, b: Vec3, c: Vec3) -> Option<([f32; 3], bool)> {
    let n = cross(sub(b, a), sub(c, a));
    let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    // Degenerate (or not finite): nothing to draw.
    if l.is_nan() || l <= 1e-12 {
        return None;
    }
    let n = [n[0] / l, n[1] / l, n[2] / l];
    // The eye is at the origin: a front face's plane passes on the side its normal points away from.
    let facing = n[0] * a.x + n[1] * a.y + n[2] * a.z < 0.0;
    Some((n, facing))
}

/// Collects a frame's world from `Game::render`.
pub struct WorldSink {
    sky: Vec<([WorldVertex; 3], f32)>,
    drawn: Vec<WorldVertex>,
    cast: Vec<WorldVertex>,
    /// The next face's order within its model.
    order: u8,
    bodies: Bodies,
    /// The far backdrop's pieces this frame.
    pieces: Vec<Piece>,
    /// The player's own faces the eye sees, this frame's and the last frame taken's (`covers`).
    player: Vec<[Vec3; 3]>,
    last_player: Vec<[Vec3; 3]>,
}

impl WorldSink {
    pub fn new() -> WorldSink {
        WorldSink { sky: Vec::new(), drawn: Vec::new(), cast: Vec::new(), order: 0, bodies: Bodies::new(), pieces: Vec::new(), player: Vec::new(), last_player: Vec::new() }
    }

    /// Whether the player's own hull covers picture pixel (`x`, `y`) in the last world taken, seen through
    /// `view`: the faces the GPU draws, projected as it projects them (the reticle hides behind the
    /// hull).
    pub fn covers(&self, view: &Viewport, x: f32, y: f32) -> bool {
        let q = (x + 0.5, y + 0.5);
        self.last_player.iter().any(|t| {
            if t.iter().any(|p| p.z < havoc::render::NEAR) {
                return false;
            }
            let [a, b, c] = t.map(|p| view.project(p));
            let side = |u: (f32, f32), v: (f32, f32)| (v.0 - u.0) * (q.1 - u.1) - (v.1 - u.1) * (q.0 - u.0);
            let (d0, d1, d2) = (side(a, b), side(b, c), side(c, a));
            (d0 >= 0.0 && d1 >= 0.0 && d2 >= 0.0) || (d0 <= 0.0 && d1 <= 0.0 && d2 <= 0.0)
        })
    }

    /// Faces drawn (the sky's and the depth-tested ones) and faces that only cast.
    pub fn counts(&self) -> (usize, usize) { (self.sky.len() + self.drawn.len() / 3, self.cast.len() / 3) }

    /// The world collected since the last call, seen through `view`, and the sink emptied for the next.
    pub fn take(&mut self, view: &Viewport) -> World {
        let mut world = World::new(WorldView { scale: [view.scale.0, view.scale.1], centre: [view.centre.0, view.centre.1], near: havoc::render::NEAR });
        // The sky's faces far to near; faces at one depth keep the order the game emitted them in.
        self.sky.sort_by(|a, b| b.1.total_cmp(&a.1));
        world.vertices.reserve(self.sky.len() * 3 + self.drawn.len() + self.cast.len());
        for (t, _) in self.sky.drain(..) {
            world.vertices.extend_from_slice(&t);
        }
        world.sky = (world.vertices.len() / 3) as u32;
        world.drawn = (self.drawn.len() / 3) as u32;
        world.cast = (self.cast.len() / 3) as u32;
        world.vertices.append(&mut self.drawn);
        world.vertices.append(&mut self.cast);
        self.take_backdrop(&mut world);
        world.sun = normalized(SUN);
        world.shade = SHADE;
        world.shadow_far = SHADOW_FAR;
        self.order = 0;
        self.last_player = std::mem::take(&mut self.player);
        world
    }
}

impl WorldSink {
    /// The backdrop's pieces into `world`: faces the eye sees, then the rest, all in camera space. When
    /// every piece moved alike since it was laid out (the sky's drift moves the whole skyline, a body
    /// moves alone), the backdrop's shadow map, drawn in their frame, stays good until their shapes
    /// change; otherwise it is drawn anew each frame.
    fn take_backdrop(&mut self, world: &mut World) {
        let pieces = std::mem::take(&mut self.pieces);
        let Some(first) = pieces.first() else { return };
        let common = pieces.iter().all(|p| p.offset == first.offset);
        let mut keys: Vec<u64> = pieces.iter().map(|p| p.key).collect();
        if !common {
            keys.extend(pieces.iter().flat_map(|p| p.offset.map(|v| v.to_bits() as u64)));
        }
        let mut h = std::hash::DefaultHasher::new();
        std::hash::Hash::hash(&keys, &mut h);
        world.backdrop_version = std::hash::Hasher::finish(&h);
        world.backdrop_offset = if common { first.offset } else { [0.0; 3] };
        let (mut seen, mut cast) = (Vec::new(), Vec::new());
        for piece in &pieces {
            for &(t, colour) in &piece.local {
                let [a, b, c] = t.map(|p| Vec3 { x: p[0] + piece.offset[0], y: p[1] + piece.offset[1], z: p[2] + piece.offset[2] });
                let Some((normal, facing)) = face(a, b, c) else { continue };
                let (list, flags) = if facing { (&mut seen, WorldVertex::BACKDROP) } else { (&mut cast, WorldVertex::BACKDROP | WorldVertex::CAST_ONLY) };
                let (info, rgba) = (WorldVertex::info(flags, 0), rgba(colour));
                list.extend([a, b, c].map(|p| WorldVertex { pos: [p.x, p.y, p.z], normal, rgba, info }));
            }
        }
        world.backdrop = (seen.len() / 3) as u32;
        world.backdrop_cast = (cast.len() / 3) as u32;
        world.vertices.append(&mut seen);
        world.vertices.append(&mut cast);
    }
}

impl Default for WorldSink {
    fn default() -> Self { WorldSink::new() }
}

impl GeometrySink for WorldSink {
    fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, color: u8, flags: u8) {
        let Some((normal, facing)) = face(a, b, c) else { return };
        let rgba = rgba(color);
        let corner = |p: Vec3, info: u32| WorldVertex { pos: [p.x, p.y, p.z], normal, rgba, info };
        let order = self.order;
        self.order = self.order.saturating_add(1);
        if flags & STATIC_SKY != 0 {
            if facing {
                let info = WorldVertex::info(WorldVertex::UNSHADOWED, 0);
                self.sky.push(([corner(a, info), corner(b, info), corner(c, info)], (a.z + b.z + c.z) / 3.0));
            }
            return;
        }
        if facing && flags & PLAYER_GEOMETRY != 0 {
            self.player.push([a, b, c]);
        }
        let (list, flags) = if facing { (&mut self.drawn, 0) } else { (&mut self.cast, WorldVertex::CAST_ONLY) };
        let info = WorldVertex::info(flags, order);
        list.extend_from_slice(&[corner(a, info), corner(b, info), corner(c, info)]);
    }

    fn begin_mesh(&mut self) { self.order = 0; }

    fn backdrop(&mut self, piece: Backdrop) -> bool {
        let piece = match piece {
            Backdrop::Peak { points, color, drift } => backdrop::peak(points, color & 15, drift, self.pieces.len()),
            Backdrop::Body { body, centre, radius, fade } => self.bodies.piece(body, centre, radius, fade),
        };
        self.pieces.push(piece);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A face the band rasteriser draws (its projected area is positive) is one the sink sees the front
    /// of, and the other way round.
    #[test]
    fn the_sink_sees_the_faces_the_rasteriser_draws() {
        let view = Viewport { width: 640.0, height: 360.0, centre: (320.0, 180.0), scale: (272.0, 239.4) };
        let mut seed = 0x1234_5678u32;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed % 2000) as f32 - 1000.0
        };
        for _ in 0..2000 {
            let p = |x: f32, y: f32, z: f32| Vec3 { x, y, z: z.abs() + 20.0 };
            let (a, b, c) = (p(next(), next(), next()), p(next(), next(), next()), p(next(), next(), next()));
            let [(ax, ay), (bx, by), (cx, cy)] = [a, b, c].map(|v| view.project(v));
            let area = (bx - ax) * (cy - ay) - (by - ay) * (cx - ax);
            let Some((n, facing)) = face(a, b, c) else { continue };
            if area.abs() > 1.0 {
                assert_eq!(facing, area > 0.0, "{a:?} {b:?} {c:?}");
            }
            assert!(((n[0] * n[0] + n[1] * n[1] + n[2] * n[2]) - 1.0).abs() < 1e-4);
        }
    }

    #[test]
    fn faces_are_sorted_into_sky_drawn_and_cast() {
        let mut sink = WorldSink::new();
        let v = |x: f32, y: f32, z: f32| Vec3 { x, y, z };
        // Front faces (anticlockwise on the picture: +x then +y up is clockwise there, so swap).
        let front = |z: f32| [v(0.0, 0.0, z), v(0.0, 10.0, z), v(10.0, 0.0, z)];
        let [a, b, c] = front(100.0);
        sink.triangle(a, b, c, 3, 0);
        sink.triangle(a, c, b, 4, 0);
        let [a, b, c] = front(900.0);
        sink.triangle(a, b, c, 5, STATIC_SKY);
        let [a, b, c] = front(1800.0);
        sink.triangle(a, b, c, 6, STATIC_SKY);
        sink.triangle(a, c, b, 7, STATIC_SKY);
        let view = Viewport { width: 640.0, height: 360.0, centre: (320.0, 180.0), scale: (272.0, 239.4) };
        let w = sink.take(&view);
        assert_eq!((w.sky, w.drawn, w.cast), (2, 1, 1));
        let colour = |t: usize| w.vertices[t * 3].rgba;
        assert_eq!([colour(0), colour(1), colour(2), colour(3)], [6, 5, 3, 4].map(rgba), "the sky far to near, then drawn, then cast");
        assert_eq!(w.vertices[9].info & 255, WorldVertex::CAST_ONLY);
        assert_eq!(w.vertices[9].info >> 8, 1, "the second face of the model");
        assert!(w.vertices[6].normal[2] < 0.0, "a front face's normal points back at the eye");
    }
}


#[cfg(test)]
mod reticle_tests {
    use super::*;
    use havoc::assets::{AssetBank, Segment};
    use havoc::game::Game;
    use havoc::host;

    /// The reticle hides behind the player's own hull: a point on the hull is covered, a point well
    /// beside it is not, and nothing is covered before a world has been taken.
    #[test]
    fn the_player_s_hull_covers_what_lies_behind_it() {
        let view = Viewport { width: 640.0, height: 360.0, centre: (320.0, 180.0), scale: (272.0, 239.4) };
        havoc::projection::set_viewport(Some(view));
        let (model, data) = (host::model_bank(0), host::segment_bank(0));
        let (bank, segment) = (AssetBank::new(&model).unwrap(), Segment::new(&data).unwrap());
        let mut game = Game::preview_at(0, 3000);
        for _ in 0..40 {
            game.tick(&segment, &bank);
        }
        game.prepare_damage_feedback_frame();
        let mut sink = WorldSink::new();
        game.render(&mut sink, &bank, &segment);
        assert!(!sink.covers(&view, 320.0, 240.0), "nothing taken yet");
        let _ = sink.take(&view);
        assert!(!sink.last_player.is_empty(), "the player's faces were seen");
        // The middle of the player's faces as the picture shows them.
        let points: Vec<(f32, f32)> = sink.last_player.iter().flat_map(|t| t.map(|p| view.project(p))).collect();
        let n = points.len() as f32;
        let centre = (points.iter().map(|p| p.0).sum::<f32>() / n, points.iter().map(|p| p.1).sum::<f32>() / n);
        assert!(sink.covers(&view, centre.0.floor(), centre.1.floor()), "the hull at {centre:?}");
        assert!(!sink.covers(&view, 20.0, 20.0), "the sky's corner");
        havoc::projection::set_viewport(None);
    }
}

#[cfg(test)]
mod backdrop_tests {
    use super::*;
    use havoc::assets::{AssetBank, Segment};
    use havoc::game::{Game, InputSample, LEFT, UP};
    use havoc::host;

    /// In steady flight the skyline's mountains only drift with the sky: the backdrop's version holds, so
    /// its shadow map is drawn once, however the ship moves. The mountains are there, solid, as are the
    /// moon's craters on its stage.
    #[test]
    fn the_backdrop_s_shadow_map_is_drawn_once_in_steady_flight() {
        let view = Viewport { width: 640.0, height: 360.0, centre: (320.0, 180.0), scale: (272.0, 239.4) };
        for (stage, least) in [(0u8, 1000u32), (12, 1500), (13, 1500)] {
            let (model, data) = (host::model_bank(stage), host::segment_bank(stage));
            let (bank, segment) = (AssetBank::new(&model).unwrap(), Segment::new(&data).unwrap());
            let mut game = Game::preview_at(stage, 3000);
            let mut sink = WorldSink::new();
            let mut versions = std::collections::BTreeSet::new();
            let mut offsets = std::collections::BTreeSet::new();
            for frame in 0..120 {
                let bits = if frame % 40 < 20 { UP | LEFT } else { 0 };
                game.sample_input(InputSample { bits, pressed: 0, ms: (frame * 20) as u16 });
                game.tick(&segment, &bank);
                game.prepare_damage_feedback_frame();
                game.render(&mut sink, &bank, &segment);
                let w = sink.take(&view);
                assert!(w.backdrop >= least, "stage {stage}: {} backdrop faces", w.backdrop);
                versions.insert(w.backdrop_version);
                offsets.insert(w.backdrop_offset.map(f32::to_bits));
            }
            assert_eq!(versions.len(), 1, "stage {stage}: the backdrop's shape held");
            if stage == 0 {
                assert!(offsets.len() > 10, "the skyline drifted with the ship: {} places", offsets.len());
            }
        }
    }
}
