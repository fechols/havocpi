use crate::Vec3;

/// A full turn in radians.
pub const TURN: f32 = core::f32::consts::TAU;

/// The C64's 256-step angle as radians: `a` 256ths of a turn.
#[inline(always)]
pub fn turns256(a: f32) -> f32 {
    a * (TURN / 256.0)
}

/// Rotation shared by every vertex of one mesh: yaw, pitch and roll (radians)
/// combined once into a row-major 3×3 matrix, `M = R_roll · R_pitch · R_yaw`,
/// with yaw on (z, x), pitch on (y, z) and roll on (x, y).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RotationMatrix {
    pub m: [[f32; 3]; 3],
}

impl RotationMatrix {
    pub const IDENTITY: Self = Self {
        m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    };

    pub fn new(yaw: f32, pitch: f32, roll: f32) -> Self {
        let (sy, cy) = yaw.sin_cos();
        let (sp, cp) = pitch.sin_cos();
        let (sr, cr) = roll.sin_cos();
        let t1 = sp * sy;
        let t2 = sp * cy;
        Self {
            m: [
                [cr * cy - sr * t1, -sr * cp, cr * sy + sr * t2],
                [sr * cy + cr * t1, cr * cp, sr * sy - cr * t2],
                [-cp * sy, sp, cp * cy],
            ],
        }
    }

    #[inline(always)]
    pub fn apply(&self, v: Vec3) -> Vec3 {
        let dot = |row: &[f32; 3]| row[0] * v.x + row[1] * v.y + row[2] * v.z;
        Vec3::new(dot(&self.m[0]), dot(&self.m[1]), dot(&self.m[2]))
    }
}

/// `sin` of an angle in 256ths of a turn, scaled to ±256 (the C64's `sin8`
/// range), for code still authored in those units.
#[inline(always)]
pub fn sin256(a: f32) -> f32 {
    256.0 * turns256(a).sin()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Vec3, b: Vec3) -> bool {
        (a.x - b.x).abs() < 1e-4 && (a.y - b.y).abs() < 1e-4 && (a.z - b.z).abs() < 1e-4
    }

    #[test]
    fn rotations_turn_the_documented_axes() {
        let q = TURN / 4.0;
        // Yaw turns +z toward +x, pitch +y toward +z... as the C64 matrices did.
        let yaw = RotationMatrix::new(q, 0.0, 0.0);
        assert!(near(yaw.apply(Vec3::new(0.0, 0.0, 1.0)), Vec3::new(1.0, 0.0, 0.0)));
        let pitch = RotationMatrix::new(0.0, q, 0.0);
        assert!(near(pitch.apply(Vec3::new(0.0, 0.0, 1.0)), Vec3::new(0.0, -1.0, 0.0)));
        let roll = RotationMatrix::new(0.0, 0.0, q);
        assert!(near(roll.apply(Vec3::new(1.0, 0.0, 0.0)), Vec3::new(0.0, 1.0, 0.0)));
        assert!(near(RotationMatrix::new(0.0, 0.0, 0.0).apply(Vec3::new(3.0, -2.0, 5.0)), Vec3::new(3.0, -2.0, 5.0)));
    }

    #[test]
    fn composed_matrices_stay_orthonormal() {
        let mut seed = 0x1234_5678u32;
        for _ in 0..1000 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let angles = [(seed & 0xff) as f32, ((seed >> 8) & 0xff) as f32, ((seed >> 16) & 0xff) as f32];
            let m = RotationMatrix::new(turns256(angles[0]), turns256(angles[1]), turns256(angles[2])).m;
            for i in 0..3 {
                for j in 0..3 {
                    let dot: f32 = (0..3).map(|k| m[i][k] * m[j][k]).sum();
                    assert!((dot - if i == j { 1.0 } else { 0.0 }).abs() < 1e-5);
                }
            }
        }
    }
}
