use havoc::assets::*;

#[allow(dead_code)]
#[path = "../src/host.rs"]
mod baked_assets;

fn put16(data: &mut [u8], at: usize, value: u16) {
    data[at..at + 2].copy_from_slice(&value.to_le_bytes());
}
fn put32(data: &mut [u8], at: usize, value: u32) {
    data[at..at + 4].copy_from_slice(&value.to_le_bytes());
}
fn seal_header(header: &mut [u8]) {
    let sum = checksum(&header[..PACKAGE_CHECKSUM_OFFSET]);
    put16(header, PACKAGE_CHECKSUM_OFFSET, sum);
}
fn header() -> [u8; PACKAGE_HEADER_SIZE] {
    let mut bytes = [0u8; PACKAGE_HEADER_SIZE];
    bytes[..4].copy_from_slice(b"SM64");
    put32(&mut bytes, 4, PACKAGE_ID);
    put32(&mut bytes, 8, COMMON_OFFSET);
    put32(&mut bytes, 12, SEGMENTS_OFFSET);
    bytes[16] = SEGMENT_COUNT;
    bytes[17] = havoc::audio::SID_COUNT as u8;
    seal_header(&mut bytes);
    bytes
}
#[test]
fn header_rejects_wrong_size_signature_version_and_directory() {
    let good = header();
    assert_eq!(validate_header(&good), Ok(()));
    assert_eq!(
        validate_header(&good[..PACKAGE_HEADER_SIZE - 1]),
        Err(AssetError::Size)
    );
    for (offset, value, expected) in [
        (0, b'X', AssetError::Magic),
        (4, 0xff, AssetError::Version),
        (8, 0xff, AssetError::Bounds),
        (12, 0xff, AssetError::Bounds),
        (16, 5, AssetError::Bounds),
        (17, 2, AssetError::Bounds),
        (17, 4, AssetError::Bounds),
    ] {
        let mut bytes = good;
        bytes[offset] = value;
        seal_header(&mut bytes);
        assert_eq!(validate_header(&bytes), Err(expected));
    }
    let mut corrupt = good;
    corrupt[18] ^= 1;
    assert_eq!(validate_header(&corrupt), Err(AssetError::Checksum));
}

#[test]
fn malformed_mesh_ranges_indices_and_colors_are_rejected() {
    let good = baked_assets::common_bank();
    assert!(AssetBank::new(&good).is_ok());
    assert!(matches!(
        AssetBank::new(&good[..COMMON_SIZE - 1]),
        Err(AssetError::Size)
    ));
    for (offset, value) in [(16, 0u16), (16, 0xfffe), (20, 0xffff), (20, MODEL_SIZE as u16)] {
        let mut bad = good;
        put16(&mut bad, offset, value);
        assert!(AssetBank::new(&bad).is_err(), "bad offset {offset}={value}");
    }
    let mut bad = good;
    bad[18] = 129;
    assert!(matches!(AssetBank::new(&bad), Err(AssetError::Bounds)));
    let mut bad = good;
    bad[18] = 0;
    assert!(matches!(AssetBank::new(&bad), Err(AssetError::Bounds)));
    let face = u16_at(&good, 20) as usize;
    let mut bad = good;
    bad[face] = good[18];
    assert!(matches!(AssetBank::new(&bad), Err(AssetError::Index)));
    let mut bad = good;
    bad[face + 3] = 16;
    assert!(matches!(AssetBank::new(&bad), Err(AssetError::Index)));
}

#[test]
fn views_return_safe_empty_values_for_unknown_meshes_and_records() {
    let bytes = baked_assets::common_bank();
    let bank = AssetBank::new(&bytes).unwrap();
    assert_eq!(bank.vertex_count(255), 0);
    assert_eq!(bank.face_count(255), 0);
    assert_eq!(bank.vertex(255, 255), havoc::Vec3::default());
    assert_eq!(bank.face(255, 255), ([0; 3], 0));
    assert_eq!(bank.shadow_spec(255), ShadowSpec::default());
    let bytes = baked_assets::segment_bank(3);
    let segment = Segment::new(&bytes).unwrap();
    assert_eq!(segment.spawn(255).kind, 0);
}

#[test]
fn malformed_segment_metadata_and_encounter_order_are_rejected() {
    let good = baked_assets::segment_bank(0);
    assert!(matches!(
        Segment::new(&good[..SEGMENT_SIZE - 1]),
        Err(AssetError::Size)
    ));
    for (offset, value) in [
        (0, b'X'),
        (4, SEGMENT_COUNT),
        (5, 4),
        (6, 16),
        (7, 201),
        (8, 4),
        (9, havoc::audio::CUE_COUNT as u8),
        (10, 5),
        (11, 6),
        (12, LAST_THEME + 1),
        (13, LAST_THEME + 1),
        (14, LAST_THEME + 1),
        (15, 1),
        (18, 0),
        (18, 4),
        (18, 8),
    ] {
        let mut bytes = good;
        bytes[offset] = value;
        assert!(Segment::new(&bytes).is_err(), "byte {offset}={value}");
    }
    let mut bad = good;
    put16(&mut bad, 16, 30_000);
    assert!(matches!(Segment::new(&bad), Err(AssetError::Bounds)));
    let mut bad = good;
    put16(&mut bad, 24, 0);
    assert!(matches!(Segment::new(&bad), Err(AssetError::Bounds)));
}

#[test]
fn dma_chunks_stop_at_reu_pages_cpu_wrap_and_end_of_installed_ram() {
    assert_eq!(dma_chunk(0x7fff0, 0x8400, 64), 16);
    assert_eq!(dma_chunk(0x80000, 0x8410, 48), 48);
    assert_eq!(dma_chunk(0x2000, 0xfff0, 64), 16);
    assert_eq!(dma_chunk(0x2000, 0xffff, 2), 1);
    assert_eq!(dma_chunk(0x7ffff, 0x8400, 2), 1);
    assert_eq!(dma_chunk(0xfffff, 0x8400, 2), 1);
    assert_eq!(dma_chunk(0x100000, 0x8400, 1), 1);
    assert_eq!(dma_chunk(0x7fffff, 0x8400, 2), 1);
    assert_eq!(dma_chunk(0x800000, 0x8400, 1), 1);
    assert_eq!(dma_chunk(0xfffff0, 0x8400, 64), 16);
    assert_eq!(dma_chunk(0xffffff, 0x8400, 2), 1);
    assert_eq!(dma_chunk(0x1000000, 0x8400, 1), 0);
    assert_eq!(dma_chunk(u32::MAX, 0x8400, 1), 0);
    assert_eq!(dma_chunk(0, 0, 0), 0);
    assert_eq!(dma_chunk(0, 0, u16::MAX), u16::MAX);
}

#[test]
fn model_only_cache_preserves_meshes_without_exposing_missing_audio() {
    let bytes = baked_assets::common_bank();
    let full = AssetBank::new(&bytes).unwrap();
    let cache = AssetBank::new(&bytes[..MODEL_SIZE]).unwrap();
    for mesh in 0..full.mesh_count() {
        assert_eq!(full.vertex_count(mesh), cache.vertex_count(mesh));
        assert_eq!(full.face_count(mesh), cache.face_count(mesh));
        for index in 0..full.vertex_count(mesh) {
            assert_eq!(full.vertex(mesh, index), cache.vertex(mesh, index));
        }
        for index in 0..full.face_count(mesh) {
            assert_eq!(full.face(mesh, index), cache.face(mesh, index));
        }
    }
    assert!(matches!(
        AssetBank::new(&bytes[..MODEL_SIZE - 1]),
        Err(AssetError::Size)
    ));
    assert!(matches!(
        AssetBank::new(&bytes[..MODEL_SIZE + 1]),
        Err(AssetError::Size)
    ));
}

#[test]
fn segment_prefix_contains_every_authored_encounter() {
    for index in 0..SEGMENT_COUNT {
        let bytes = baked_assets::segment_bank(index);
        let full = Segment::new(&bytes).unwrap();
        let cache = Segment::new(&bytes[..SEGMENT_CACHE_SIZE]).unwrap();
        assert_eq!(cache.index(), full.index());
        assert_eq!(cache.terrain(), full.terrain());
        assert_eq!(cache.ground_color(), full.ground_color());
        assert_eq!(cache.stage_info(), full.stage_info());
        assert_eq!(cache.spawn_count(), full.spawn_count());
        for record in 0..full.spawn_count() {
            let a = full.spawn(record);
            let b = cache.spawn(record);
            assert_eq!(
                (a.distance, a.kind, a.x, a.y, a.flags),
                (b.distance, b.kind, b.x, b.y, b.flags)
            );
        }
    }
}

#[test]
fn both_segment_forms_enforce_the_62_record_cache_limit() {
    let mut bytes = baked_assets::segment_bank(3);
    bytes[7] = MAX_SEGMENT_SPAWNS;
    for index in 0..MAX_SEGMENT_SPAWNS as usize {
        let at = 16 + index * 8;
        put16(&mut bytes, at, index as u16 * 100);
        bytes[at + 2] = FIGHTER;
    }
    let last = 16 + (MAX_SEGMENT_SPAWNS as usize - 1) * 8;
    bytes[last + 3] = 1;
    put16(&mut bytes, last + 4, i16::MIN as u16);
    put16(&mut bytes, last + 6, i16::MAX as u16);
    assert!(Segment::new(&bytes).is_ok());
    let cache = Segment::new(&bytes[..SEGMENT_CACHE_SIZE]).unwrap();
    let spawn = cache.spawn(MAX_SEGMENT_SPAWNS - 1);
    assert_eq!(
        (spawn.distance, spawn.kind, spawn.flags),
        (6100, FIGHTER, 1)
    );
    assert_eq!((spawn.x, spawn.y), (i16::MIN, i16::MAX));
    assert_eq!(cache.spawn(MAX_SEGMENT_SPAWNS).kind, 0);
    for count in [MAX_SEGMENT_SPAWNS + 1, 200, 255] {
        bytes[7] = count;
        assert!(matches!(Segment::new(&bytes), Err(AssetError::Bounds)));
        assert!(matches!(
            Segment::new(&bytes[..SEGMENT_CACHE_SIZE]),
            Err(AssetError::Bounds)
        ));
    }
    assert!(matches!(
        Segment::new(&bytes[..SEGMENT_CACHE_SIZE - 1]),
        Err(AssetError::Size)
    ));
    assert!(matches!(
        Segment::new(&bytes[..SEGMENT_CACHE_SIZE + 1]),
        Err(AssetError::Size)
    ));
}

#[test]
fn trusted_views_match_prior_validation_of_the_same_immutable_bytes() {
    let models = baked_assets::common_bank();
    let _validated = AssetBank::new(&models).unwrap();
    // SAFETY: the full bank was validated above; this is its unchanged model prefix.
    let model_cache = unsafe { AssetBank::from_validated(&models[..MODEL_SIZE]) };
    assert_eq!(model_cache.vertex_count(PLAYER), 8);
    let bytes = baked_assets::segment_bank(1);
    let validated = Segment::new(&bytes).unwrap();
    // SAFETY: the full segment was validated above; this is its unchanged cache prefix.
    let cache = unsafe { Segment::from_validated(&bytes[..SEGMENT_CACHE_SIZE]) };
    assert_eq!(cache.spawn_count(), validated.spawn_count());
    assert_eq!(cache.index(), 1);
}

#[test]
fn stage_model_banks_keep_twenty_six_distinct_enemy_shapes_and_shared_player_assets() {
    let common = baked_assets::common_bank();
    let first = AssetBank::new(&common).unwrap();
    let mut shapes = Vec::new();
    for level in 0..SEGMENT_COUNT {
        let bytes = baked_assets::model_bank(level);
        let bank = AssetBank::new(&bytes).unwrap();
        let info = preview_stage_info(level);
        let profile = info.enemy_profile;
        assert_eq!(bank.level(), level);
        assert_eq!(bank.enemy_count(), if info.boss_kind != 0 { 2 } else { 3 });
        for kind in 1..=bank.enemy_count() {
            assert!(bank.vertex_count(kind) <= 10);
            assert!(bank.face_count(kind) <= 16);
            let shape: Vec<_> = (0..bank.vertex_count(kind))
                .map(|index| bank.vertex(kind, index))
                .collect();
            if !shapes.contains(&shape) {
                shapes.push(shape);
            }
            let spec = bank.enemy(kind);
            // Kill awards are baked in 25-point score units: 250 and 100 points.
            assert_eq!(spec.score, if kind == 3 { 10 } else { 4 });
            // Boss stages expose two escorts, so every checked spec is a
            // regular enemy at three halves of its authored size.
            assert_eq!(
                (spec.shot_radius, spec.ram_radius),
                (enemy_scaled(19) as u8, enemy_scaled(18) as u8)
            );
            assert_eq!(
                spec.center_y,
                if kind != TURRET || profile == 1 {
                    0
                } else {
                    (enemy_scaled(18) - 8) as i8
                }
            );
            assert_eq!(
                spec.hp,
                [[3, 2, 6], [2, 3, 4], [4, 2, 6], [3, 2, 6]][profile as usize][kind as usize - 1]
            );
        }
        for kind in [0, bank.enemy_count() + 1, 255] {
            assert_eq!(bank.enemy(kind), EnemySpec::default());
        }
        // Obstacle buildings are traced per stage from its painting.
        for mesh in [PLAYER, CRYSTAL, MEDAL] {
            if level == 17 && mesh == CRYSTAL {
                continue; // The final stage reserves this unused slot for child Guardians.
            }
            assert_eq!(bank.vertex_count(mesh), first.vertex_count(mesh));
            assert_eq!(bank.face_count(mesh), first.face_count(mesh));
            for index in 0..bank.vertex_count(mesh) {
                assert_eq!(bank.vertex(mesh, index), first.vertex(mesh, index));
            }
            for index in 0..bank.face_count(mesh) {
                assert_eq!(bank.face(mesh, index), first.face(mesh, index));
            }
        }
        if level == 0 {
            assert_eq!(&bytes, &common[..MODEL_SIZE]);
        }
    }
    // Fourteen terrestrial silhouettes plus two newly authored aircraft per
    // orbital mission. Ground guns retain their original silhouettes.
    assert_eq!(shapes.len(), 26);
}

#[test]
fn completed_enemy_surfaces_keep_ground_bases_and_original_vertex_bounds() {
    let check = |bank: &AssetBank<'_>, mesh, counts, expected_min, expected_max| {
        assert_eq!((bank.vertex_count(mesh), bank.face_count(mesh)), counts);
        let mut min = [i16::MAX; 3];
        let mut max = [i16::MIN; 3];
        for index in 0..bank.vertex_count(mesh) {
            let vertex = bank.vertex(mesh, index);
            for (axis, value) in [vertex.x, vertex.y, vertex.z].map(|value| value as i16).into_iter().enumerate() {
                min[axis] = min[axis].min(value);
                max[axis] = max[axis].max(value);
            }
        }
        assert_eq!(
            (min, max),
            (expected_min, expected_max),
            "level {}/mesh {mesh}",
            bank.level()
        );
    };
    // Independently recorded target extents: ground models keep their -8 base.
    // Regular enemies scale by three halves about the origin; the boss side
    // unit in slot three (level 11) and the carrier assembly keep doubling.
    for (level, mesh, counts, min, max) in [
        (0, FIGHTER, (6, 8), [-40, -10, -45], [40, 15, 37]),
        (0, DIVER, (5, 6), [-27, -15, -48], [27, 27, 30]),
        (0, TURRET, (9, 14), [-30, -8, -42], [30, 31, 30]),
        (2, FIGHTER, (8, 16), [-57, -10, -42], [57, 7, 39]),
        (2, DIVER, (7, 10), [-51, -25, -52], [51, 51, 43]),
        (2, TURRET, (9, 14), [-22, -42, -51], [22, 42, 21]),
        (6, FIGHTER, (10, 16), [-48, -10, -57], [48, 16, 33]),
        (6, DIVER, (6, 8), [-18, -12, -72], [18, 13, 51]),
        (6, TURRET, (9, 14), [-51, -8, -58], [51, 26, 37]),
        (11, FIGHTER, (8, 12), [-45, -15, -42], [45, 19, 37]),
        (11, DIVER, (6, 8), [-25, -18, -63], [25, 40, 40]),
        (11, TURRET, (9, 14), [-40, -16, -56], [40, 36, 40]),
    ] {
        let bytes = baked_assets::model_bank(level);
        check(&AssetBank::new(&bytes).unwrap(), mesh, counts, min, max);
    }
    for level in 0..12 {
        let bytes = baked_assets::model_bank(level);
        assert_eq!(bytes.len(), MODEL_SIZE);
        let bank = AssetBank::new(&bytes).unwrap();
        let (min, max) = match level {
            3 => ([-190, -48, -164], [190, 60, 130]),
            7 => ([-176, -40, -156], [176, 116, 136]),
            _ => ([-170, -32, -172], [170, 76, 160]),
        };
        check(&bank, CARRIER, (10, 16), min, max);
        // Player, pickups and scenery preserve their original dimensions.
        check(&bank, PLAYER, (8, 12), [-36, -7, -27], [36, 12, 36]);
        check(&bank, CRYSTAL, (6, 8), [-13, -20, -13], [13, 20, 13]);
        // Obstacles traced from the stage paintings fill the same boxes as
        // the meshes they replace (the cave and ash spires stand taller);
        // the rest keep the original shared meshes.
        let traced = |mesh, min: [i16; 3], max: [i16; 3]| {
            let (vertices, faces) = (bank.vertex_count(mesh), bank.face_count(mesh));
            assert!(vertices <= 12 && faces <= 20, "level {level}/mesh {mesh}");
            check(&bank, mesh, (vertices, faces), min, max);
        };
        match level {
            5 | 6 | 7 | 10 | 11 => traced(BUILDING, [-22, 0, -22], [22, 60, 22]),
            _ => check(&bank, BUILDING, (8, 12), [-22, 0, -22], [22, 60, 22]),
        }
        match level {
            1 => traced(ROCK, [-24, 0, -22], [26, 63, 22]),
            3 | 4 => traced(ROCK, [-32, 0, -30], [35, 63, 30]),
            8 => traced(ROCK, [-32, 0, -30], [35, 56, 30]),
            0 | 2 | 9 => traced(ROCK, [-32, 0, -30], [35, 42, 30]),
            _ => check(&bank, ROCK, (6, 8), [-32, 0, -30], [35, 42, 30]),
        }
    }
}

#[test]
fn child_guardian_mesh_reuses_an_unspawned_slot_and_preserves_its_open_aperture() {
    let bytes = baked_assets::model_bank(17);
    let bank = AssetBank::new(&bytes).unwrap();
    assert_eq!((bank.vertex_count(CRYSTAL), bank.face_count(CRYSTAL)), (16, 32));
    assert_eq!(bank.shadow_spec(CRYSTAL), ShadowSpec::default());
    let segment_bytes = baked_assets::segment_bank(17);
    let segment = Segment::new(&segment_bytes).unwrap();
    assert!((0..segment.spawn_count()).all(|index| segment.spawn(index).kind != CRYSTAL));
    for vertex in 0..bank.vertex_count(CRYSTAL) {
        let point = bank.vertex(CRYSTAL, vertex);
        assert_eq!(point.z, 0.0);
        assert!(point.x.abs() <= 70.0 && point.y.abs() <= 55.0);
        assert!(point.x.abs() >= 14.0 || point.y.abs() >= 25.0);
    }
    // Every face bridges one edge of the inner and outer rings. No triangle
    // crosses the center or fills the opening containing the exposed core.
    for face in 0..bank.face_count(CRYSTAL) {
        let indices = bank.face(CRYSTAL, face).0;
        assert!(indices.iter().any(|&vertex| vertex < 8));
        assert!(indices.iter().any(|&vertex| vertex >= 8));
    }
    let used = u16_at(&bytes, 20 + MEDAL as usize * 8) as usize
        + bank.face_count(MEDAL) as usize * 4;
    assert!(used <= SHADOW_SPECS_OFFSET);
}

#[test]
fn every_baked_model_has_outward_solids_and_explicit_thin_panel_backs() {
    use std::collections::BTreeMap;

    for level in 0..SEGMENT_COUNT {
        let bytes = baked_assets::model_bank(level);
        let bank = AssetBank::new(&bytes).unwrap();
        let info = preview_stage_info(level);
        // The medal has its own closed-component and attached-relief tests.
        for mesh in 0..MEDAL {
            let faces: Vec<_> = (0..bank.face_count(mesh))
                .map(|face| bank.face(mesh, face))
                .collect();
            let mut panel = vec![false; faces.len()];
            let mut pairs = 0;
            for (index, &(indices, color)) in faces.iter().enumerate() {
                if panel[index] {
                    continue;
                }
                let [a, b, c] = indices.map(|vertex| bank.vertex(mesh, vertex));
                let ab = [b.x - a.x, b.y - a.y, b.z - a.z].map(|value| value as i64);
                let ac = [c.x - a.x, c.y - a.y, c.z - a.z].map(|value| value as i64);
                assert_ne!(
                    [
                        ab[1] * ac[2] - ab[2] * ac[1],
                        ab[2] * ac[0] - ab[0] * ac[2],
                        ab[0] * ac[1] - ab[1] * ac[0],
                    ],
                    [0; 3],
                    "stage {level}, mesh {mesh}, face {index} collapsed when baked"
                );
                let reverse = [indices[0], indices[2], indices[1]];
                if let Some(back) = (index + 1..faces.len()).find(|&other| {
                    !panel[other]
                        && (0..3).any(|offset| {
                            (0..3).all(|corner| {
                                faces[other].0[corner] == reverse[(corner + offset) % 3]
                            })
                        })
                }) {
                    assert_eq!(faces[back].1, color, "thin panels retain their material");
                    panel[index] = true;
                    panel[back] = true;
                    pairs += 1;
                }
            }
            let expected_pairs = match mesh {
                CRYSTAL if level == 17 => 16,
                FIGHTER if info.theme < FIRST_ORBITAL_THEME && info.enemy_profile == 1 => 6,
                FIGHTER if info.theme < FIRST_ORBITAL_THEME && info.enemy_profile == 2 => 2,
                DIVER if info.theme < FIRST_ORBITAL_THEME && info.enemy_profile == 1 => 2,
                TURRET if info.enemy_profile != 1 => 1,
                _ => 0,
            };
            assert_eq!(pairs, expected_pairs, "stage {level}, mesh {mesh}");

            let mut edges = BTreeMap::<(u8, u8), Vec<(usize, i8)>>::new();
            for (face, &(indices, _)) in faces.iter().enumerate() {
                if panel[face] {
                    continue;
                }
                for [a, b] in [
                    [indices[0], indices[1]],
                    [indices[1], indices[2]],
                    [indices[2], indices[0]],
                ] {
                    edges
                        .entry((a.min(b), a.max(b)))
                        .or_default()
                        .push((face, if a < b { 1 } else { -1 }));
                }
            }
            for (edge, uses) in &edges {
                assert!(
                    uses.len() == 2 && uses[0].1 == -uses[1].1,
                    "stage {level}, mesh {mesh}, solid edge {edge:?}: {uses:?}"
                );
            }
            let mut visited = panel;
            for start in 0..faces.len() {
                if visited[start] {
                    continue;
                }
                let mut pending = vec![start];
                let mut volume = 0i64;
                while let Some(face) = pending.pop() {
                    if visited[face] {
                        continue;
                    }
                    visited[face] = true;
                    let [a, b, c] = faces[face].0.map(|index| {
                        let point = bank.vertex(mesh, index);
                        [point.x, point.y, point.z].map(|value| value as i64)
                    });
                    volume += a[0] * (b[1] * c[2] - b[2] * c[1])
                        + a[1] * (b[2] * c[0] - b[0] * c[2])
                        + a[2] * (b[0] * c[1] - b[1] * c[0]);
                    for uses in edges.values() {
                        if uses[0].0 == face {
                            pending.push(uses[1].0);
                        } else if uses[1].0 == face {
                            pending.push(uses[0].0);
                        }
                    }
                }
                assert!(volume > 0, "stage {level}, mesh {mesh} has an inward solid");
            }
        }
    }
}

#[test]
fn sma6_banks_reserve_shadow_tail_and_reject_old_culling_contracts() {
    for level in 0..SEGMENT_COUNT {
        let bytes = baked_assets::model_bank(level);
        assert_eq!(&bytes[..4], b"SMA6");
        for mesh in 0..MODEL_COUNT {
            let descriptor = 16 + mesh as usize * 8;
            assert_eq!(bytes[descriptor + 7], 0);
            let end = u16_at(&bytes, descriptor + 4) as usize + bytes[descriptor + 3] as usize * 4;
            assert!(
                end <= SHADOW_SPECS_OFFSET,
                "stage {level}, mesh {mesh} exceeds its bank"
            );
            for old_flags in [1, 255] {
                let mut bad = bytes;
                bad[descriptor + 7] = old_flags;
                assert!(matches!(AssetBank::new(&bad), Err(AssetError::Bounds)));
            }
        }
        let mut old = bytes;
        old[..4].copy_from_slice(b"SMA5");
        assert!(matches!(AssetBank::new(&old), Err(AssetError::Magic)));
    }
    // An older version, and the last package with 8-bit vertices.
    for previous in [0x534D0B00, 0x534D1100] {
        let mut previous_package = header();
        put32(&mut previous_package, 4, previous);
        seal_header(&mut previous_package);
        assert_eq!(validate_header(&previous_package), Err(AssetError::Version));
    }
}

#[test]
fn shadow_descriptors_cover_scaled_mesh_bounds_in_every_bank() {
    assert_eq!(SHADOW_SPECS_OFFSET, MODEL_SIZE - 128);
    assert_eq!(SHADOW_SPEC_SIZE, 12);
    for level in 0..SEGMENT_COUNT {
        let bytes = baked_assets::model_bank(level);
        let bank = AssetBank::new(&bytes).unwrap();
        for id in 0..MODEL_COUNT {
            let shape = bank.shadow_spec(id);
            let expected = match id {
                PLAYER => (1, 0),
                FIGHTER => (1, 2),
                DIVER => (3, 2),
                CARRIER => (2, 0),
                ROCK if level >= 12 => (3, 0),
                _ => (0, 0),
            };
            assert_eq!(
                (shape.family, shape.heading),
                expected,
                "level {level}, mesh {id}"
            );
            if shape.family == 0 {
                assert_eq!(shape, ShadowSpec::default());
                continue;
            }
            let points: Vec<_> = (0..bank.vertex_count(id))
                .map(|v| bank.vertex(id, v))
                .collect();
            for (center, half, values) in [
                (shape.offset_x, shape.half_x, points.iter().map(|p| p.x).collect::<Vec<_>>()),
                (shape.offset_z, shape.half_z, points.iter().map(|p| p.z).collect::<Vec<_>>()),
            ] {
                // Whole-unit descriptors covering the exact (fractional) extent.
                let min = values.iter().copied().fold(f32::MAX, f32::min);
                let max = values.iter().copied().fold(f32::MIN, f32::max);
                let (center, half) = (f32::from(center), f32::from(half));
                assert!(half > 0.0);
                assert!(center - half <= min && center + half >= max);
                assert!(half * 2.0 - (max - min) <= 2.0, "tight baked extent");
            }
        }
        assert!(
            bytes[SHADOW_SPECS_OFFSET + MODEL_COUNT as usize * SHADOW_SPEC_SIZE..]
                .iter()
                .all(|&v| v == 0)
        );
    }
}

#[test]
fn malformed_shadow_records_padding_and_mesh_overlap_are_rejected() {
    let good = baked_assets::model_bank(0);
    for (offset, value) in [
        (SHADOW_SPECS_OFFSET, 5),
        (SHADOW_SPECS_OFFSET + 1, 4),
        (SHADOW_SPECS_OFFSET + 10, 1),
        (
            SHADOW_SPECS_OFFSET + TURRET as usize * SHADOW_SPEC_SIZE + 1,
            1,
        ),
        (
            SHADOW_SPECS_OFFSET + MODEL_COUNT as usize * SHADOW_SPEC_SIZE,
            1,
        ),
        (MODEL_SIZE - 1, 1),
    ] {
        let mut bad = good;
        bad[offset] = value;
        assert!(
            matches!(AssetBank::new(&bad), Err(AssetError::Bounds)),
            "offset {offset}"
        );
    }
    for (offset, value) in [
        (2, 0x8000),
        (4, 1025),
        (6, 0),
        (8, 0),
        (6, 1025),
        (8, 0xffff),
    ] {
        let mut bad = good;
        put16(&mut bad, SHADOW_SPECS_OFFSET + offset, value);
        assert!(matches!(AssetBank::new(&bad), Err(AssetError::Bounds)));
    }
    let mut bad = good;
    put16(&mut bad, 20, SHADOW_SPECS_OFFSET as u16 - 3);
    assert!(matches!(AssetBank::new(&bad), Err(AssetError::Bounds)));
}

#[test]
fn every_actor_mesh_is_fully_behind_the_near_plane_at_the_retire_depth() {
    // Actors keep rendering down to the retire depth, so no mesh may still
    // reach the near plane there; otherwise it would vanish while visible.
    for level in 0..SEGMENT_COUNT {
        let bytes = baked_assets::model_bank(level);
        let bank = AssetBank::new(&bytes).unwrap();
        for mesh in [FIGHTER, DIVER, TURRET, BUILDING, ROCK] {
            let front = (0..bank.vertex_count(mesh))
                .map(|index| bank.vertex(mesh, index).z)
                .fold(f32::MIN, f32::max);
            assert!(
                havoc::game::ACTOR_RETIRE_Z + front < havoc::render::NEAR,
                "level {level} mesh {mesh} reaches z {front}"
            );
        }
    }
}

#[test]
fn model_directory_rejects_unsupported_layout_and_corrupt_checksums() {
    let good = baked_assets::model_directory();
    assert_eq!(validate_model_directory(&good), Ok(()));
    assert_eq!(
        validate_model_directory(&good[..MODEL_DIRECTORY_SIZE - 1]),
        Err(AssetError::Size)
    );
    for (offset, value, expected) in [
        (0, b'X', AssetError::Magic),
        (4, 3, AssetError::Bounds),
        (5, 1, AssetError::Version),
        (6, 1, AssetError::Bounds),
        (8, 1, AssetError::Bounds),
        (12 + SEGMENT_COUNT as usize * 2, 1, AssetError::Bounds),
    ] {
        let mut bad = good;
        bad[offset] = value;
        seal_header(&mut bad);
        assert_eq!(validate_model_directory(&bad), Err(expected));
    }
    let mut bad = good;
    bad[12] ^= 1;
    assert_eq!(validate_model_directory(&bad), Err(AssetError::Checksum));
    assert_eq!(model_checksum(&good, SEGMENT_COUNT), 0);
    assert_eq!(model_checksum(&good[..31], 0), 0);
    for level in 0..SEGMENT_COUNT {
        assert_eq!(
            model_checksum(&good, level),
            checksum(&baked_assets::model_bank(level))
        );
    }
}

#[test]
fn model_identity_descriptors_and_vertex_ranges_are_checked() {
    let good = baked_assets::model_bank(0);
    for (offset, value) in [
        (5, SEGMENT_COUNT),
        (6, 2),
        (7, 6),
        (ENEMY_SPECS_OFFSET, 0),
        (ENEMY_SPECS_OFFSET, 255),
        (ENEMY_SPECS_OFFSET + 2, 0),
        (ENEMY_SPECS_OFFSET + 3, 0),
        (ENEMY_SPECS_OFFSET + 6, 0),
        (ENEMY_SPECS_OFFSET + 6, 255),
        (ENEMY_SPECS_OFFSET + 7, 2),
    ] {
        let mut bad = good;
        bad[offset] = value;
        assert!(
            AssetBank::new(&bad).is_err(),
            "accepted malformed byte {offset}"
        );
    }
    let mut bad = good;
    put16(&mut bad, ENEMY_SPECS_OFFSET + 4, 0);
    assert!(AssetBank::new(&bad).is_err());
    put16(&mut bad, ENEMY_SPECS_OFFSET + 4, 100);
    put16(&mut bad, 16, 80);
    assert!(
        AssetBank::new(&bad).is_err(),
        "mesh vertices overlap enemy descriptors"
    );
    let mut bad = baked_assets::model_bank(3);
    bad[6] = 3;
    assert!(AssetBank::new(&bad).is_err());
}

#[test]
fn enemy_timing_leaves_room_for_repeats_without_moving_hazards() {
    let counts = [
        35, 28, 30, 12, 28, 31, 30, 12, 33, 33, 33, 14, 23, 23, 23, 23, 17, 17,
    ];
    let space_hazards: [&[u16]; 6] = [
        &[2400, 5200, 8200, 11200, 14300, 17400, 20500, 23600, 26700],
        &[2700, 5600, 8600, 11600, 14700, 17800, 20800, 23900, 27000],
        &[2500, 5500, 8500, 11500, 14500, 17500, 20600, 23700, 26800],
        &[2600, 5600, 8600, 11600, 14600, 17600, 20600, 23600, 26600],
        &[2400, 5200, 8000, 10800, 13600, 16400],
        &[2700, 5500, 8300, 11100, 13900, 16700],
    ];
    let mut enemies = 0;
    let mut hazards = 0;
    for stage in 0..SEGMENT_COUNT {
        let bytes = baked_assets::segment_bank(stage);
        let segment = Segment::new(&bytes).unwrap();
        let records: Vec<_> = (0..segment.spawn_count())
            .map(|i| segment.spawn(i))
            .collect();
        let combat: Vec<_> = records
            .iter()
            .filter(|s| matches!(s.kind, FIGHTER | DIVER | TURRET))
            .collect();
        assert_eq!(combat.len(), counts[stage as usize], "stage {stage}");
        for spawn in &combat {
            assert!(
                u32::from(spawn.distance) + 1350 < SEGMENT_DISTANCE,
                "stage {stage} repeat crosses its boundary"
            );
            if stage >= 16 {
                assert!(
                    spawn.distance + 1350 < 20_000,
                    "stage {stage} repeat reaches the final boss entrance"
                );
            }
        }
        if stage == 0 {
            // Preserve the opening timing and reward. Lateral lanes are
            // derived from the hull envelopes and audited separately.
            let opening: Vec<_> = combat[..3]
                .iter()
                .map(|s| (s.distance, s.kind, s.y, s.flags))
                .collect();
            assert_eq!(
                opening,
                [
                    (1140, FIGHTER, 35, 0),
                    (1235, FIGHTER, 35, 1),
                    (1330, FIGHTER, 35, 0)
                ]
            );
            assert_eq!(
                combat.iter().find(|s| s.kind == TURRET).unwrap().distance,
                4845
            );
        }
        let actual: Vec<_> = records
            .iter()
            .filter(|s| matches!(s.kind, ROCK | BUILDING))
            .map(|s| s.distance)
            .collect();
        let expected = if stage >= 12 {
            space_hazards[stage as usize - 12].to_vec()
        } else if segment.stage_info().boss_kind == 0 {
            (0..6)
                .map(|i| 2200 + i * 4300 + u16::from(stage) * 40)
                .collect()
        } else {
            // Terrestrial boss stages: three props on the approach only.
            (0..3)
                .map(|i| 1800 + i * 2000 + u16::from(stage) * 40)
                .collect()
        };
        assert_eq!(actual, expected, "stage {stage} hazard timing changed");
        enemies += combat.len();
        hazards += actual.len();
    }
    assert_eq!((enemies, hazards), (445, 111));
}

#[test]
fn authored_rosters_cover_their_local_types_and_keep_boss_turrets_out_of_actor_slots() {
    let mut scripts = Vec::new();
    for level in 0..SEGMENT_COUNT {
        let bytes = baked_assets::segment_bank(level);
        let segment = Segment::new(&bytes).unwrap();
        let info = segment.stage_info();
        assert_eq!(info, preview_stage_info(level));
        assert_eq!(core::mem::size_of::<StageInfo>(), 8);
        assert!(segment.spawn_count() <= MAX_SEGMENT_SPAWNS);
        if level == 0 {
            assert_eq!(segment.spawn_count(), 41);
        }
        let script = bytes[16..16 + segment.spawn_count() as usize * 8].to_vec();
        assert!(
            !scripts.contains(&script),
            "duplicated stage {level} script"
        );
        scripts.push(script);
        let mut counts = [0; 8];
        for record in 0..segment.spawn_count() {
            let spawn = segment.spawn(record);
            counts[spawn.kind as usize] += 1;
            assert_eq!(spawn.flags & !3, 0);
            if spawn.flags & SMALL_DEBRIS != 0 {
                assert_eq!(spawn.kind, ROCK);
                assert!(level >= 12);
            }
        }
        assert!(counts[1] > 0 && counts[2] > 0);
        if info.boss_kind == 0 && level < 12 {
            assert!(counts[3] > 0);
        } else {
            assert_eq!(counts[3], 0);
        }
        assert_eq!(
            counts[6] + counts[7],
            if level >= 12 {
                if info.boss_kind != 0 {
                    6
                } else {
                    9
                }
            } else if info.boss_kind != 0 {
                3
            } else {
                6
            }
        );
    }
    let mut bad = baked_assets::segment_bank(3);
    bad[18] = TURRET;
    assert!(matches!(Segment::new(&bad), Err(AssetError::Bounds)));
}

#[test]
fn eighteen_stage_profiles_cover_terrestrial_and_orbital_campaign_with_contiguous_crossings() {
    assert_eq!(SEGMENT_COUNT, 18);
    assert_eq!(SEGMENT_DISTANCE * SEGMENT_COUNT as u32, 540_000);
    assert_eq!(StageInfo::FIRST, preview_stage_info(0));
    assert_eq!(PACKAGE_HEADER_SIZE as u32, MODEL_DIRECTORY_OFFSET);
    assert!(MODEL_DIRECTORY_OFFSET + MODEL_DIRECTORY_SIZE as u32 <= COMMON_OFFSET);
    assert!(COMMON_OFFSET + COMMON_SIZE as u32 <= SEGMENTS_OFFSET);
    assert_eq!(
        SEGMENTS_OFFSET + SEGMENT_SIZE as u32 * SEGMENT_COUNT as u32,
        0xc000
    );
    assert_eq!(
        MODEL_BANKS_OFFSET + MODEL_SIZE as u32 * SEGMENT_COUNT as u32,
        0x1e000
    );
    assert_eq!(MODEL_BANKS_OFFSET, SEGMENTS_OFFSET + SEGMENT_SIZE as u32 * SEGMENT_COUNT as u32);
    assert_eq!(DIGITAL_MUSIC_OFFSET, 0x80000);
    assert_eq!(REU_SIZE, 16 * 1024 * 1024);
    assert_eq!(DIGITAL_MUSIC_OFFSET, havoc::digital::MUSIC_OFFSET);
    assert_eq!(DIGITAL_VICTORY_OFFSET, havoc::digital::HAMMOND_OFFSET);
    assert_eq!(DIGITAL_RING_OFFSET, havoc::digital::RING_OFFSET);
    assert_eq!(DIGITAL_RING_OFFSET + DIGITAL_RING_SIZE, REU_SIZE);
    assert!(havoc::digital::ASSET_BYTES <= DIGITAL_MUSIC_CAPACITY);
    assert!(
        havoc::digital::Track::HammondRocker
            .descriptor()
            .asset_bytes
            <= DIGITAL_VICTORY_CAPACITY
    );
    let mut bosses = Vec::new();
    for stage in 0..SEGMENT_COUNT {
        let bytes = baked_assets::segment_bank(stage);
        let info = Segment::new(&bytes).unwrap().stage_info();
        assert_eq!(info, baked_assets::stage_info(stage));
        assert!(!baked_assets::stage_name(stage).is_empty());
        assert_eq!(
            info.simulation_profile(),
            match info.boss_kind {
                0 => info.enemy_profile,
                4 => 6,
                5 => 5,
                kind => 3 + kind,
            }
        );
        if info.boss_kind != 0 {
            bosses.push((stage, info.boss_kind));
        }
        if stage != 0 {
            assert_eq!(info.previous_theme, preview_stage_info(stage - 1).theme);
        }
        if stage + 1 < SEGMENT_COUNT {
            assert_eq!(info.next_theme, preview_stage_info(stage + 1).theme);
        }
    }
    assert_eq!(bosses, [(3, 1), (7, 2), (11, 3), (16, 4), (17, 5)]);
}

#[test]
fn orbital_hazards_are_mixed_in_three_dimensions_and_stop_before_the_final_bosses() {
    for level in 12..SEGMENT_COUNT {
        let bytes = baked_assets::segment_bank(level);
        let segment = Segment::new(&bytes).unwrap();
        let hazards: Vec<_> = (0..segment.spawn_count())
            .map(|i| segment.spawn(i))
            .filter(|spawn| spawn.kind == ROCK)
            .collect();
        assert!(hazards.iter().any(|s| s.flags == SMALL_DEBRIS));
        assert!(hazards.iter().any(|s| s.flags == 0));
        assert!(hazards.iter().any(|s| s.y < 0));
        assert!(hazards.iter().any(|s| s.y > 60));
        assert!(hazards.iter().any(|s| s.x < 0));
        assert!(hazards.iter().any(|s| s.x > 0));
        assert!((0..segment.spawn_count()).all(|i| segment.spawn(i).kind != TURRET));
        if level >= 16 {
            assert!((0..segment.spawn_count()).all(|i| segment.spawn(i).distance < 20_000));
        }
    }
    for (level, kind, flags) in [
        (0, ROCK, SMALL_DEBRIS),
        (12, FIGHTER, SMALL_DEBRIS),
        (12, ROCK, 4),
    ] {
        let mut bytes = baked_assets::segment_bank(level);
        bytes[18] = kind;
        bytes[19] = flags;
        assert!(matches!(Segment::new(&bytes), Err(AssetError::Bounds)));
    }
}

#[test]
fn orbital_meshes_fit_the_unchanged_cache_and_keep_tumbling_obstacles_centered() {
    // Independently recorded pre-detail bounds: visual facets must not change
    // obstacle size, the fragment's half scale, or its baked shadow footprint.
    let rock_bounds = [
        [(-38, 31), (-37, 37), (-35, 35)],
        [(-34, 34), (-46, 46), (-27, 27)],
        [(-45, 45), (-19, 19), (-43, 43)],
        [(-28, 28), (-29, 29), (-38, 38)],
        [(-35, 35), (-22, 22), (-45, 45)],
        [(-40, 40), (-40, 40), (-32, 32)],
    ];
    for level in 12..SEGMENT_COUNT {
        let bytes = baked_assets::model_bank(level);
        let bank = AssetBank::new(&bytes).unwrap();
        let extent = |kind, axis: fn(havoc::Vec3) -> f32| {
            let values: Vec<_> = (0..bank.vertex_count(kind))
                .map(|i| axis(bank.vertex(kind, i)) as i16)
                .collect();
            (*values.iter().min().unwrap(), *values.iter().max().unwrap())
        };
        let (low, high) = extent(ROCK, |v| v.y);
        assert_eq!(low, -high);
        assert_eq!(
            [extent(ROCK, |v| v.x), (low, high), extent(ROCK, |v| v.z)],
            rock_bounds[level as usize - 12],
            "stage {level}: asteroid dimensions changed"
        );
        assert_eq!((bank.vertex_count(ROCK), bank.face_count(ROCK)), (12, 20));
        let colors: std::collections::BTreeSet<_> = (0..bank.face_count(ROCK))
            .map(|index| bank.face(ROCK, index).1)
            .collect();
        assert_eq!(colors, [11, 12, 15].into_iter().collect());
        // The origin must remain inside every facet, not merely inside a
        // positive-volume shell, so tumbling never reveals inward faces.
        for index in 0..bank.face_count(ROCK) {
            let [a, b, c] = bank.face(ROCK, index).0.map(|vertex| {
                let p = bank.vertex(ROCK, vertex);
                [p.x, p.y, p.z].map(|value| value as i64)
            });
            let volume = a[0] * (b[1] * c[2] - b[2] * c[1])
                + a[1] * (b[2] * c[0] - b[0] * c[2])
                + a[2] * (b[0] * c[1] - b[1] * c[0]);
            assert!(
                volume > 0,
                "stage {level}: asteroid facet {index} faces inward"
            );
        }
        let used =
            u16_at(&bytes, 20 + MEDAL as usize * 8) as usize + bank.face_count(MEDAL) as usize * 4;
        assert!(used <= SHADOW_SPECS_OFFSET);
        if level == 16 {
            let (front, rear) = extent(CARRIER, |v| v.z);
            assert!(
                rear - front >= 800,
                "the orbital carrier must read as a capital ship"
            );
        }
        if level == 17 {
            let (bottom, top) = extent(CARRIER, |v| v.y);
            assert!(
                top - bottom >= 400,
                "the gate must span the flight corridor"
            );
            assert_eq!(bank.vertex_count(CARRIER), 32);
        }
    }
}

#[test]
fn asteroid_detail_distance_keeps_coarse_shell_closed_and_transforms_both_sizes() {
    use havoc::{emit_mesh, math::RotationMatrix, GeometrySink, Vec3};
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct Capture(Vec<([Vec3; 3], u8, u8)>);
    impl GeometrySink for Capture {
        fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, color: u8, flags: u8) {
            self.0.push(([a, b, c], color, flags));
        }
    }
    let coarse = [
        ([0, 1, 3], 12),
        ([0, 3, 2], 15),
        ([0, 4, 1], 11),
        ([0, 2, 4], 11),
        ([1, 5, 3], 12),
        ([3, 5, 2], 15),
        ([1, 4, 5], 11),
        ([2, 5, 4], 11),
    ];
    // The lower-detail table must itself be a closed outward shell using only
    // the original vertex prefix, including while the detailed bank is loaded.
    let mut edges = BTreeMap::<(u8, u8), Vec<i8>>::new();
    for ([a, b, c], _) in coarse {
        for [from, to] in [[a, b], [b, c], [c, a]] {
            edges
                .entry((from.min(to), from.max(to)))
                .or_default()
                .push(if from < to { 1 } else { -1 });
        }
    }
    assert!(edges
        .values()
        .all(|uses| uses.len() == 2 && uses[0] == -uses[1]));
    for level in 12..SEGMENT_COUNT {
        let bytes = baked_assets::model_bank(level);
        let bank = AssetBank::new(&bytes).unwrap();
        for (face, _) in coarse {
            let [a, b, c] = face.map(|index| {
                let v = bank.vertex(ROCK, index);
                [v.x, v.y, v.z].map(|value| value as i64)
            });
            let volume = a[0] * (b[1] * c[2] - b[2] * c[1])
                + a[1] * (b[2] * c[0] - b[0] * c[2])
                + a[2] * (b[0] * c[1] - b[1] * c[0]);
            assert!(volume > 0, "stage {level}: coarse asteroid faces inward");
        }
        for half in [false, true] {
            let threshold = if half { 160.0 } else { 320.0 };
            for z in [threshold - 1.0, threshold, threshold + 1.0, 900.0] {
                for angles in [[0u8, 0, 0], [32, 83, 201], [128, 64, 192], [255; 3]] {
                    let [yaw, pitch, roll] = angles.map(|angle| havoc::math::turns256(f32::from(angle)));
                    let position = Vec3::new(-57.0, 43.0, z);
                    let rotation = RotationMatrix::new(yaw, pitch, roll);
                    let scale = if half { 0.5 } else { 1.0 };
                    let direct = |index| rotation.apply(bank.vertex(ROCK, index) * scale) + position;
                    let faces = if z >= threshold {
                        coarse.to_vec()
                    } else {
                        (0..bank.face_count(ROCK))
                            .map(|index| bank.face(ROCK, index))
                            .collect()
                    };
                    let expected: Vec<_> = faces
                        .into_iter()
                        .map(|(indices, color)| (indices.map(direct), color, 0))
                        .collect();
                    let mut actual = Capture::default();
                    emit_mesh(&mut actual, &bank, ROCK, position, yaw, pitch, roll, half);
                    assert_eq!(actual.0, expected, "stage {level}, depth {z}, half {half}");
                }
            }
        }
    }
    let bytes = baked_assets::model_bank(0);
    let bank = AssetBank::new(&bytes).unwrap();
    let mut ground = Capture::default();
    emit_mesh(
        &mut ground,
        &bank,
        ROCK,
        Vec3::new(0.0, 0.0, 900.0),
        0.0,
        0.0,
        0.0,
        false,
    );
    assert_eq!(ground.0.len(), bank.face_count(ROCK) as usize);
    for (index, (_, color, _)) in ground.0.iter().enumerate() {
        assert_eq!(*color, bank.face(ROCK, index as u8).1);
    }
}

#[test]
fn dreadnought_blue_hull_preserves_its_size_and_clearance_above_the_gray_deck() {
    let bytes = baked_assets::model_bank(16);
    let bank = AssetBank::new(&bytes).unwrap();
    let mut min = [i16::MAX; 3];
    let mut max = [i16::MIN; 3];
    for vertex in 0..bank.vertex_count(CARRIER) {
        let point = bank.vertex(CARRIER, vertex);
        // The yellow markings are the highest surface of the scenery deck.
        assert!(point.y > -103.0, "boss vertex intersects the flight deck");
        for (axis, value) in [point.x, point.y, point.z].map(|value| value as i16).into_iter().enumerate() {
            min[axis] = min[axis].min(value);
            max[axis] = max[axis].max(value);
        }
    }
    // The authored hull at the boss scale, exactly (no longer rounded to
    // the old 8-bit vertex grid).
    assert_eq!(min, [-330, -50, -440]);
    assert_eq!(max, [330, 120, 410]);

    // The four closed boxes are the main hull, bridge, and two nacelles.
    // Check each large hull component so a blue bridge alone cannot satisfy
    // the contrast requirement while the flight deck remains gray on gray.
    for (faces, accent) in [(0..12, 15), (24..36, 8), (36..48, 8)] {
        let mut palette = 0u16;
        for face in faces {
            palette |= 1 << bank.face(CARRIER, face).1;
        }
        assert_eq!(palette, (1 << 6) | (1 << 14) | (1 << accent));
    }
}
