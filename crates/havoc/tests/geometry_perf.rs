use havoc::{
    assets::{AssetBank, MODEL_COUNT, MODEL_DATA_OFFSET, VERTEX_BYTES},
    emit_mesh, math, GeometrySink, Vec3,
};

#[allow(dead_code)]
#[path = "../src/host.rs"]
mod baked_assets;

#[derive(Default)]
struct Capture(Vec<([Vec3; 3], u8, u8)>);

impl GeometrySink for Capture {
    fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, color: u8, flags: u8) {
        self.0.push(([a, b, c], color, flags));
    }
}

/// A bank whose nine meshes share the stored vertices, scaled by `scale`, with
/// two faces: (0, 1, 2) and (2, last, 0). Descriptor bytes six and seven stay
/// reserved.
fn bank_bytes(points: &[[i8; 3]], scale: f32) -> Vec<u8> {
    let mut bytes = baked_assets::model_bank(0).to_vec();
    let faces = MODEL_DATA_OFFSET + points.len() * VERTEX_BYTES;
    for id in 0..MODEL_COUNT as usize {
        let at = 16 + id * 8;
        bytes[at..at + 2].copy_from_slice(&(MODEL_DATA_OFFSET as u16).to_le_bytes());
        bytes[at + 2] = points.len() as u8;
        bytes[at + 3] = 2;
        bytes[at + 4..at + 6].copy_from_slice(&(faces as u16).to_le_bytes());
        bytes[at + 6] = 0;
        bytes[at + 7] = 0;
    }
    for (index, point) in points.iter().enumerate() {
        for (axis, value) in point.iter().enumerate() {
            let at = MODEL_DATA_OFFSET + index * VERTEX_BYTES + axis * 4;
            bytes[at..at + 4].copy_from_slice(&(f32::from(*value) * scale).to_le_bytes());
        }
    }
    bytes[faces..faces + 8].copy_from_slice(&[0, 1, 2, 5, 2, points.len() as u8 - 1, 0, 7]);
    bytes
}

fn check_mesh(bank: &AssetBank<'_>, angles: [u8; 3], half: bool, position: Vec3) {
    let [yaw, pitch, roll] = angles.map(|angle| math::turns256(f32::from(angle)));
    // The reference applies the composed matrix to every stored vertex
    // directly; emit_mesh must match it through its vertex array and fallback.
    let matrix = math::RotationMatrix::new(yaw, pitch, roll);
    let scale = if half { 0.5 } else { 1.0 };
    let direct = |index| matrix.apply(bank.vertex(0, index) * scale) + position;
    let expected: Vec<_> = (0..2)
        .map(|face| {
            let (indices, color) = bank.face(0, face);
            (indices.map(direct), color, 0)
        })
        .collect();
    let mut actual = Capture::default();
    emit_mesh(&mut actual, bank, 0, position, yaw, pitch, roll, half);
    assert_eq!(actual.0, expected, "angles={angles:?}, half={half}");
}

fn test_points(count: usize) -> Vec<[i8; 3]> {
    (0..count)
        .map(|index| {
            let i = index as i32;
            [
                (i * 17 - 113).rem_euclid(255) - 127,
                (127 - i * 11).rem_euclid(255) - 127,
                (i * 23 - 19).rem_euclid(255) - 127,
            ]
            .map(|c| c as i8)
        })
        .collect()
}

#[test]
fn matrix_mesh_rotation_matches_the_direct_reference_for_every_vertex_count() {
    for vertices in [4, 32, 40, 128] {
        let points = test_points(vertices);
        for scale in [1.0, 2.0, 8.0, 0.37] {
            let bytes = bank_bytes(&points, scale);
            let bank = AssetBank::new(&bytes).unwrap();
            let position = Vec3::new(80.0, -70.0, 900.0);
            for angle in (0..=255).step_by(5) {
                for axis in 0..3 {
                    let mut angles = [0; 3];
                    angles[axis] = angle;
                    for half in [false, true] {
                        check_mesh(&bank, angles, half, position);
                    }
                }
            }
            let mut random = 0x1a6b_77f3_u32;
            for index in 0..512 {
                random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let angles = [random as u8, (random >> 8) as u8, (random >> 16) as u8];
                check_mesh(&bank, angles, index % 3 == 0, position);
            }
        }
    }
}

#[test]
fn identity_rotation_reproduces_stored_coordinates_and_adds_translation_exactly() {
    let points = [[-128i8, 127, -1], [127, -128, 0], [-1, 1, 1], [0, 0, -1]];
    for shift in 0..=3 {
        let bytes = bank_bytes(&points, f32::from(1u16 << shift));
        let bank = AssetBank::new(&bytes).unwrap();
        // With no rotation the matrix is the identity, so every stored
        // coordinate comes back exactly.
        let identity = math::RotationMatrix::new(0.0, 0.0, 0.0);
        assert_eq!(identity.m, math::RotationMatrix::IDENTITY.m);
        let unit = f32::from(1u16 << shift);
        for (index, point) in points.iter().enumerate() {
            let stored = Vec3::new(
                f32::from(point[0]) * unit,
                f32::from(point[1]) * unit,
                f32::from(point[2]) * unit,
            );
            assert_eq!(bank.vertex(0, index as u8), stored, "shift {shift}");
            assert_eq!(identity.apply(stored), stored, "shift {shift}");
        }
        // The old i16 path saturated far translations; f32 simply adds them,
        // and these whole-unit sums are exact.
        for offset in [i16::MIN, -1, 0, 1, i16::MAX].map(f32::from) {
            let position = Vec3::new(offset, offset, offset);
            check_mesh(&bank, [0; 3], false, position);
            let mut actual = Capture::default();
            emit_mesh(&mut actual, &bank, 0, position, 0.0, 0.0, 0.0, false);
            let (indices, _) = bank.face(0, 0);
            assert_eq!(actual.0[0].0, indices.map(|index| bank.vertex(0, index) + position));
        }
    }
}

#[test]
fn composed_matrix_is_orthonormal_and_matches_single_axis_pairs() {
    // Single-axis rotations must reproduce the classic pair matrices.
    for angle in 0..=255u8 {
        let radians = math::turns256(f32::from(angle));
        let (s, c) = radians.sin_cos();
        let near = |actual: [[f32; 3]; 3], expected: [[f32; 3]; 3], what: &str| {
            for (row, expected_row) in actual.iter().zip(expected) {
                for (entry, expected) in row.iter().zip(expected_row) {
                    havoc::assert_near!(*entry, expected, 1e-6, "{what} {angle}: {actual:?}");
                }
            }
        };
        let yaw = math::RotationMatrix::new(radians, 0.0, 0.0);
        near(yaw.m, [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]], "yaw");
        let pitch = math::RotationMatrix::new(0.0, radians, 0.0);
        near(pitch.m, [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]], "pitch");
        let roll = math::RotationMatrix::new(0.0, 0.0, radians);
        near(roll.m, [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]], "roll");
    }
    // The f32 equivalent of the old Q8 bounds: every composed matrix is a
    // rotation (orthonormal rows), so it preserves lengths.
    let mut random = 0x5bd1_e995_u32;
    for _ in 0..4096 {
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let [yaw, pitch, roll] =
            [random as u8, (random >> 8) as u8, (random >> 16) as u8].map(|a| math::turns256(f32::from(a)));
        let m = math::RotationMatrix::new(yaw, pitch, roll);
        for i in 0..3 {
            for j in 0..3 {
                let dot: f32 = (0..3).map(|k| m.m[i][k] * m.m[j][k]).sum();
                havoc::assert_near!(dot, if i == j { 1.0 } else { 0.0 }, 1e-5, "{m:?}");
            }
        }
        let v = m.apply(Vec3::new(100.0, 0.0, 0.0));
        let length = (v.x * v.x + v.y * v.y + v.z * v.z).sqrt();
        havoc::assert_near!(length, 100.0, 1e-3, "{m:?} -> {v:?}");
    }
}
