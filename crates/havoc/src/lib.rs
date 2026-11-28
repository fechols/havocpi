extern crate self as havoc;

pub mod assets;
mod asteroid;
pub mod audio;
pub mod cells;
pub mod detail;
pub mod digital;
pub mod digital_clock;
pub mod game;
/// The campaign: stage, encounter and mesh banks generated in code (std only).
#[cfg(feature = "host-tools")]
#[allow(dead_code)]
pub mod host;
pub mod hud;
pub mod hud_sprites;
pub mod math;
pub mod presentation;
pub mod projection;
pub mod render;
pub mod reticle;
pub mod scenery;
pub mod shadow;
pub mod space_dust;
pub mod transition;
pub mod victory;
/// `assert_near!` and `assert_vec_near!`, also for the integration tests.
#[doc(hidden)]
pub mod test_util;

/// A point or offset in camera or world space: +X right, +Y up, +Z forward, in world units.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
#[repr(C)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0, z: 0.0 };

    #[inline(always)]
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }
}

impl core::ops::Add for Vec3 {
    type Output = Self;
    #[inline(always)]
    fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}
impl core::ops::Sub for Vec3 {
    type Output = Self;
    #[inline(always)]
    fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}
impl core::ops::Neg for Vec3 {
    type Output = Self;
    #[inline(always)]
    fn neg(self) -> Self {
        Self::new(-self.x, -self.y, -self.z)
    }
}
impl core::ops::Mul<f32> for Vec3 {
    type Output = Self;
    #[inline(always)]
    fn mul(self, s: f32) -> Self {
        Self::new(self.x * s, self.y * s, self.z * s)
    }
}
impl core::ops::AddAssign for Vec3 {
    #[inline(always)]
    fn add_assign(&mut self, o: Self) {
        *self = *self + o;
    }
}
impl core::ops::SubAssign for Vec3 {
    #[inline(always)]
    fn sub_assign(&mut self, o: Self) {
        *self = *self - o;
    }
}

// The player, selected ground actors and the Dreadnought preserve coverage
// against exterior terrain and ground shadows without changing foreground order.
pub(crate) const TERRAIN_CLEAR_GEOMETRY: u8 = 0x20;
pub(crate) const EXTERIOR_TERRAIN: u8 = 0x40;
// Preparation-only identity: only the player's hull and attached exhaust.
pub(crate) const PLAYER_GEOMETRY: u8 = 0x80;
pub trait GeometrySink {
    fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, color: u8, flags: u8);
    /// Avoid building decorative silhouettes when this scene has no shadow plane.
    fn shadow_enabled(&self) -> bool {
        false
    }
    /// Decorative objects register a value-only silhouette while their overlay is loaded.
    fn shadow_caster(&mut self, _caster: shadow::Caster) {}
    /// Projected sinks expose transactions; authoring-only captures do not.
    fn checkpoint(&self) -> Option<render::Checkpoint> {
        None
    }
    fn rollback(&mut self, _: render::Checkpoint) {
        panic!("geometry sink does not support transactions");
    }
    /// Preserve foreground-first tie order when scenery was projected first.
    fn scenery_last(&mut self, _: u16) {}
    /// Draw one mesh instance. The default is the reference path below; the
    /// native scene sink overrides it with the asm mesh kernel.
    #[allow(clippy::too_many_arguments)]
    fn mesh(
        &mut self,
        bank: &assets::AssetBank<'_>,
        id: u8,
        position: Vec3,
        yaw: f32,
        pitch: f32,
        roll: f32,
        half: bool,
    ) where
        Self: Sized,
    {
        emit_mesh_reference(self, bank, id, position, yaw, pitch, roll, half);
    }
}

/// Emit a mesh in camera coordinates. Angles are in radians.
/// `half` draws the instance at half size (small debris fragments).
#[allow(clippy::too_many_arguments)]
#[inline(always)]
pub fn emit_mesh(
    sink: &mut impl GeometrySink,
    bank: &assets::AssetBank<'_>,
    id: u8,
    position: Vec3,
    yaw: f32,
    pitch: f32,
    roll: f32,
    half: bool,
) {
    sink.mesh(bank, id, position, yaw, pitch, roll, half);
}

/// The reference mesh path: every vertex rotated once, faces indexing the
/// results and reaching the sink one triangle at a time.
#[allow(clippy::too_many_arguments)]
#[inline(never)]
pub fn emit_mesh_reference(
    sink: &mut impl GeometrySink,
    bank: &assets::AssetBank<'_>,
    id: u8,
    position: Vec3,
    yaw: f32,
    pitch: f32,
    roll: f32,
    half: bool,
) {
    const CACHED_VERTICES: usize = 128;
    let mut vertices = [Vec3::ZERO; CACHED_VERTICES];
    let transform = MeshTransform {
        position,
        rotation: math::RotationMatrix::new(yaw, pitch, roll),
        scale: if half { 0.5 } else { 1.0 },
        id,
    };
    let coarse = asteroid::coarse(bank, id, position.z, half);
    let vertex_count = if coarse { 6 } else { bank.vertex_count(id) };
    let face_count = if coarse { 8 } else { bank.face_count(id) };
    for index in 0..(vertex_count as usize).min(CACHED_VERTICES) {
        vertices[index] = transformed_mesh_vertex(bank, &transform, index as u8);
    }
    for face in 0..face_count {
        let (indices, color) = if coarse {
            let [a, b, c, color] = asteroid::COARSE_FACES[face as usize];
            ([a, b, c], color)
        } else {
            bank.face(id, face)
        };
        let mut points = [Vec3::ZERO; 3];
        for corner in 0..3 {
            let index = indices[corner];
            points[corner] = if (index as usize) < CACHED_VERTICES {
                vertices[index as usize]
            } else {
                transformed_mesh_vertex(bank, &transform, index)
            };
        }
        sink.triangle(points[0], points[1], points[2], color, 0);
    }
}

struct MeshTransform {
    position: Vec3,
    rotation: math::RotationMatrix,
    scale: f32,
    id: u8,
}

#[inline(always)]
fn transformed_mesh_vertex(
    bank: &assets::AssetBank<'_>,
    transform: &MeshTransform,
    index: u8,
) -> Vec3 {
    transform.rotation.apply(bank.vertex(transform.id, index) * transform.scale) + transform.position
}
