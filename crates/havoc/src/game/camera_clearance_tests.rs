//! Host-side authoring audit. Bounds come from the production geometry path,
//! including roll and both distance/budget proxy silhouettes.
use super::*;
use crate::render::NEAR;
use core::cell::RefCell;
use std::{collections::HashMap, vec::Vec};

// The chase camera is 40 + y/4 for the ship's y in ±65; it is no longer
// truncated to whole units, so its range is 23.75..=56.25 (was 24..=56).
const CAMERA_LOW: f32 = 40.0 - 65.0 / 4.0;
const CAMERA_HIGH: f32 = 40.0 + 65.0 / 4.0;
// At z=8 the 160x200 viewport is x=[-8,8], y=[-800/133,800/133].
// Separations are scaled by 133 so the vertical half-height stays a whole number.
const MARGIN_133: f32 = 133.0;

#[derive(Clone, Copy, Debug)]
struct Bounds {
    min: [f32; 3],
    max: [f32; 3],
}

impl Bounds {
    fn point(p: Vec3) -> Self {
        let p = [p.x, p.y, p.z];
        Self { min: p, max: p }
    }

    fn union(self, other: Self) -> Self {
        Self {
            min: core::array::from_fn(|axis| self.min[axis].min(other.min[axis])),
            max: core::array::from_fn(|axis| self.max[axis].max(other.max[axis])),
        }
    }

    fn at(self, p: Vec3) -> Self {
        let p = [p.x, p.y, p.z];
        Self {
            min: core::array::from_fn(|axis| self.min[axis] + p[axis]),
            max: core::array::from_fn(|axis| self.max[axis] + p[axis]),
        }
    }

    fn crosses_near(self) -> bool {
        self.min[2] <= NEAR && self.max[2] >= NEAR
    }

    /// Separation from the union of every legal chase/attract camera rectangle.
    /// One separating axis suffices; a negative result means overlap in XY.
    fn clearance_133(self, camera_low: f32, camera_high: f32) -> f32 {
        [
            (self.min[0] - 8.0) * 133.0,
            (-8.0 - self.max[0]) * 133.0,
            (self.min[1] - camera_high) * 133.0 - 800.0,
            (camera_low - self.max[1]) * 133.0 - 800.0,
        ]
        .into_iter()
        .fold(f32::MIN, f32::max)
    }
}

#[derive(Default)]
struct Capture(Option<Bounds>);

impl GeometrySink for Capture {
    fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, _: u8, _: u8) {
        for point in [a, b, c] {
            let point = Bounds::point(point);
            self.0 = Some(self.0.map_or(point, |old| old.union(point)));
        }
    }
}

/// An enemy's rendered bounds by age (its roll is continuous in the age now,
/// so poses are rendered on demand and cached by their exact age).
struct Geometry<'a> {
    game: RefCell<Game>,
    bank: &'a AssetBank<'a>,
    phases: RefCell<HashMap<u32, [Bounds; 2]>>,
    envelope: Bounds,
}

impl Geometry<'_> {
    fn render(&self, age: f32) -> [Bounds; 2] {
        let mut game = self.game.borrow_mut();
        game.actors[0].age = age;
        // A plain capture receives the full hull at 174 and forces the same
        // two-face proxy used by either distance or exhausted frame budgets.
        core::array::from_fn(|proxy| {
            let mut capture = Capture::default();
            game.render_combat(
                &mut SceneBudget {
                    sink: &mut capture,
                    count: 0,
                    limit: if proxy == 0 { 174 } else { 2 },
                    camera_y: 0.0,
                    color_override: 0,
                    extra_flags: 0,
                },
                self.bank,
            );
            capture.0.expect("every enemy has geometry")
        })
    }

    fn phase(&self, age: f32, proxy: usize) -> Bounds {
        *self
            .phases
            .borrow_mut()
            .entry(age.to_bits())
            .or_insert_with(|| self.render(age))
            .get(proxy)
            .unwrap()
    }
}

fn geometry<'a>(stage: u8, kind: u8, bank: &'a AssetBank<'a>) -> Geometry<'a> {
    let mut game = Game::new();
    game.reset_scene(Mode::Attract, stage, 0.0);
    game.actors[0] = Actor {
        kind,
        hp: bank.enemy(kind).hp,
        ..Actor::EMPTY
    };
    let mut shape = Geometry {
        game: RefCell::new(game),
        bank,
        phases: RefCell::new(HashMap::new()),
        envelope: Bounds::point(Vec3::ZERO),
    };
    // The roll turns continuously with the age, so sample it at quarter beats
    // (half a 256th of a turn) over the integer table's former 256-beat span.
    shape.envelope = (0..1024)
        .flat_map(|quarter| shape.render(quarter as f32 / 4.0))
        .reduce(Bounds::union)
        .unwrap();
    shape
}

#[derive(Clone, Copy, Debug)]
#[allow(dead_code)] // Fields are retained in the diagnostic Debug report.
struct Witness {
    spawn: u8,
    repeat: bool,
    seed: u8,
    kind: u8,
    age: f32,
    proxy: bool,
    bounds: Bounds,
}

#[test]
fn near_rectangle_predicate_detects_the_original_lowland_failure_and_exact_margin() {
    let original = Bounds {
        min: [-87.0, 28.0, 1.0],
        max: [-7.0, 53.0, 83.0],
    };
    assert!(original.crosses_near());
    assert!(original.clearance_133(40.0, 40.0) < 0.0);
    for (left, clear) in [(8.0, 0.0), (9.0, 133.0), (10.0, 266.0)] {
        let bound = Bounds {
            min: [left, 35.0, 7.0],
            max: [left + 20.0, 45.0, 9.0],
        };
        assert_eq!(bound.clearance_133(40.0, 40.0), clear);
    }
    let before_plane = Bounds {
        min: [-2.0, 38.0, 9.0],
        max: [2.0, 42.0, 10.0],
    };
    assert!(!before_plane.crosses_near());
    // The plane is not a slab: the one-unit margin only expands its XY edges.
    let behind_plane = Bounds {
        min: [-2.0, 38.0, 6.0],
        max: [2.0, 42.0, 7.0],
    };
    assert!(!behind_plane.crosses_near());
}

#[test]
fn every_authored_enemy_seed_and_repeat_has_a_safe_swept_flyby() {
    let player = Vec3::new(0.0, 0.0, PLAYER_Z);
    let mut total = 0usize;
    let mut failures = Vec::new();
    for stage in 0..assets::SEGMENT_COUNT {
        let model_bytes = enemies::authored::model_bank(stage);
        let segment_bytes = enemies::authored::segment_bank(stage);
        let bank = AssetBank::new(&model_bytes).unwrap();
        let segment = Segment::new(&segment_bytes).unwrap();
        let shapes: Vec<_> = (1..=bank.enemy_count())
            .map(|kind| geometry(stage, kind, &bank))
            .collect();
        let mut game = Game::new();
        game.reset_scene(Mode::Attract, stage, 0.0);
        let mut minimum = f32::MAX;
        let mut closest = None;
        let mut stage_total = 0usize;
        let mut failed_variants = 0usize;
        let mut first_failure = None;
        for index in 0..segment.spawn_count() {
            let spawn = segment.spawn(index);
            if !matches!(spawn.kind, assets::FIGHTER | assets::DIVER | assets::TURRET) {
                continue;
            }
            let shape = &shapes[usize::from(spawn.kind - 1)];
            for repeat in [false, true] {
                let distance = spawn.distance + if repeat { ENEMY_REPEAT_DISTANCE } else { 0 };
                let late = f32::from((8 - distance % 8) % 8);
                let token = index | if repeat { 0x80 } else { 0 };
                for seed in 0..=u8::MAX {
                    game.actors.fill(Actor::EMPTY);
                    game.encounter_seed = seed;
                    game.spawn_encounter(spawn, late, &bank, token);
                    let mut actor = game.actors[0];
                    assert_eq!(actor.kind, spawn.kind);
                    total += 1;
                    stage_total += 1;
                    let mut failed = false;
                    // Independent actors cannot be destroyed by the player or
                    // hidden by pool exhaustion, death, or section transitions.
                    while actor.pos.z >= ACTOR_RETIRE_Z {
                        let previous = actor;
                        actor.age += 1.0;
                        enemies::step(segment.stage_info().enemy_profile, &mut actor, &player, 0);
                        assert!(actor.age < 800.0, "unbounded lifetime, stage {stage}");
                        if previous.pos.z.min(actor.pos.z) + shape.envelope.min[2] > NEAR {
                            continue;
                        }
                        // Check each rendering representation separately here;
                        // the union-envelope proof below also covers arbitrary
                        // mesh/proxy switches between consecutive frames.
                        for proxy in 0..2 {
                            let swept = shape
                                .phase(previous.age, proxy)
                                .at(previous.pos)
                                .union(shape.phase(actor.age, proxy).at(actor.pos));
                            if !swept.crosses_near() {
                                continue;
                            }
                            let gap = swept.clearance_133(CAMERA_LOW, CAMERA_HIGH);
                            let witness = Witness {
                                spawn: index,
                                repeat,
                                seed,
                                kind: spawn.kind,
                                age: actor.age,
                                proxy: proxy != 0,
                                bounds: swept,
                            };
                            if gap < MARGIN_133 {
                                failed = true;
                                first_failure.get_or_insert(witness);
                            }
                            if gap < minimum {
                                minimum = gap;
                                closest = Some(witness);
                            }
                        }
                    }
                    failed_variants += usize::from(failed);
                }
            }
        }
        assert!(closest.is_some(), "stage {stage} has no audited flybys");
        std::println!(
            "stage {stage:02} {}: {failed_variants}/{stage_total} failed variants; minimum clearance {minimum}/133 world units; closest {closest:?}; first failure {first_failure:?}",
            enemies::authored::stage_name(stage)
        );
        if failed_variants != 0 {
            failures.push((stage, failed_variants, first_failure));
        }
    }
    assert!(total > 0, "campaign contains no auditable enemies");
    std::println!("audited {total} independently surviving enemy variants");
    assert!(failures.is_empty(), "unsafe stage variants: {failures:?}");
}

#[test]
fn pursuit_corridors_are_invariant_under_every_legal_player_input() {
    // Absolute paths must also fit the intervals used by the authoring proof.
    // Two periods leave no unsampled whole-beat phase.
    for (profile, kind, amplitude) in [
        (0, assets::FIGHTER, 64.0f32),
        (1, assets::DIVER, 32.0),
        (2, assets::FIGHTER, 32.0),
        (3, assets::FIGHTER, 32.0),
    ] {
        for origin in [-180.0f32, 180.0] {
            for age in 0..512u16 {
                let mut actor = Actor {
                    kind,
                    hp: 1,
                    origin_x: origin,
                    age: f32::from(age),
                    pos: Vec3::new(origin, 0.0, 1200.0),
                    ..Actor::EMPTY
                };
                enemies::step(profile, &mut actor, &Vec3::default(), 0);
                assert!(
                    (origin - amplitude..=origin + amplitude).contains(&actor.pos.x),
                    "absolute path profile {profile}, kind {kind}, age {age}"
                );
            }
        }
    }
    // The steering map is monotone in both current X and target X. Checking
    // their endpoints at every phase proves this interval invariant by
    // induction for arbitrary sequences, including adversarial direction changes.
    // (A thousandth of a unit absorbs f32 rounding at the lane edge.)
    for profile in [0, 3] {
        for origin in -180..=180i16 {
            let origin = f32::from(origin);
            for age in 0..256u16 {
                for x in [origin - 32.0, origin + 32.0] {
                    for player_x in [-100.0, 100.0] {
                        for z in [0.0, 1200.0] {
                            let mut actor = Actor {
                                kind: assets::DIVER,
                                hp: 1,
                                pos: Vec3::new(x, 0.0, z),
                                origin_x: origin,
                                age: f32::from(age),
                                ..Actor::EMPTY
                            };
                            enemies::step(profile, &mut actor, &Vec3::new(player_x, 0.0, PLAYER_Z), 0);
                            assert!((origin - 32.001..=origin + 32.001).contains(&actor.pos.x),
                                "profile {profile}, origin {origin}, age {age}, x {x}, target {player_x}, z {z}");
                        }
                    }
                }
            }
        }
    }
}

fn assert_crossing_finishes_before_near(stage: u8, kind: u8, shape: &Geometry<'_>) {
    let profile = assets::preview_stage_info(stage).enemy_profile;
    let player = Vec3::new(0.0, 0.0, PLAYER_Z);
    for origin in [-115.0f32, 115.0] {
        for late in 0..1600u16 {
            let mut actor = Actor {
                kind,
                hp: 1,
                pos: Vec3::new(origin, 0.0, 1736.0 - f32::from(late)),
                origin_x: origin,
                // As spawned: the beats since the rail reached the encounter.
                age: f32::from(late) / SPEED,
                ..Actor::EMPTY
            };
            let settled = if profile == 1 {
                origin - origin.signum() * 220.0
            } else {
                origin
            };
            // 1736 is the lowest randomized entry depth. Larger entry depths
            // only delay the near-plane encounter; they cannot restart a feint.
            assert!(actor.pos.z + shape.envelope.min[2] > NEAR);
            while actor.pos.z >= ACTOR_RETIRE_Z {
                let previous = actor;
                actor.age += 1.0;
                enemies::step(profile, &mut actor, &player, 0);
                let swept = shape
                    .envelope
                    .at(previous.pos)
                    .union(shape.envelope.at(actor.pos));
                if swept.crosses_near() {
                    assert_eq!((previous.pos.x, actor.pos.x), (settled, settled),
                        "stage {stage}, kind {kind}, late {late}, age {} crosses during inward travel", actor.age);
                }
                assert!(actor.age < 800.0);
            }
        }
    }
}

#[test]
fn authored_envelopes_prove_clearance_for_all_player_paths_and_late_handoffs() {
    // Unlike sampled gameplay, this proof discards Y entirely for flyers and
    // combines every pose with the entire reachable X interval. It therefore
    // covers every player Y, camera height, roll phase, and lateness 0..1599.
    for stage in 0..assets::SEGMENT_COUNT {
        let model_bytes = enemies::authored::model_bank(stage);
        let segment_bytes = enemies::authored::segment_bank(stage);
        let bank = AssetBank::new(&model_bytes).unwrap();
        let segment = Segment::new(&segment_bytes).unwrap();
        let profile = segment.stage_info().enemy_profile;
        let shapes: Vec<_> = (1..=bank.enemy_count())
            .map(|kind| geometry(stage, kind, &bank))
            .collect();
        if profile == 1 {
            assert_crossing_finishes_before_near(stage, assets::FIGHTER, &shapes[0]);
        } else if profile == 2 {
            assert_crossing_finishes_before_near(stage, assets::DIVER, &shapes[1]);
        }
        let mut game = Game::new();
        game.reset_scene(Mode::Attract, stage, 0.0);
        for index in 0..segment.spawn_count() {
            let spawn = segment.spawn(index);
            if !matches!(spawn.kind, assets::FIGHTER | assets::DIVER | assets::TURRET) {
                continue;
            }
            for repeat in [false, true] {
                for seed in 0..=u8::MAX {
                    game.actors.fill(Actor::EMPTY);
                    game.encounter_seed = seed;
                    game.spawn_encounter(spawn, 0.0, &bank, index | if repeat { 0x80 } else { 0 });
                    let actor = game.actors[0];
                    let mut bound = shapes[usize::from(spawn.kind - 1)].envelope.at(actor.pos);
                    bound.min[2] = NEAR;
                    bound.max[2] = NEAR;
                    if spawn.kind != assets::TURRET {
                        let (offset, amplitude) = match (profile, spawn.kind) {
                            (0, assets::FIGHTER) => (0.0, 64.0),
                            (1, assets::FIGHTER) => {
                                assert_ne!(actor.origin_x, 0.0);
                                (-actor.origin_x.signum() * 220.0, 0.0)
                            }
                            (2, assets::DIVER) => (0.0, 0.0),
                            _ => (0.0, 32.0),
                        };
                        bound.min[0] += offset - amplitude;
                        bound.max[0] += offset + amplitude;
                        // Infinite vertical freedom makes the horizontal proof
                        // independent of homing history and camera correlation.
                        bound.min[1] = -10000.0;
                        bound.max[1] = 10000.0;
                    }
                    assert!(bound.clearance_133(CAMERA_LOW, CAMERA_HIGH) >= MARGIN_133,
                        "stage {stage}, spawn {index}, kind {}, repeat {repeat}, seed {seed}, origin {:?}, envelope {bound:?}",
                        spawn.kind, actor.pos);
                }
            }
        }
    }
}

#[test]
fn camera_height_range_and_all_boss_components_remain_covered() {
    for player_y in -65..=65i16 {
        assert!((CAMERA_LOW..=CAMERA_HIGH)
            .contains(&scene_camera_y(Mode::Playing, f32::from(player_y), 0.0)));
    }
    for ticks in 0..1024u16 {
        assert!((CAMERA_LOW..=CAMERA_HIGH)
            .contains(&scene_camera_y(Mode::Attract, 0.0, f32::from(ticks))));
    }
    for stage in 0..assets::SEGMENT_COUNT {
        if assets::preview_stage_info(stage).boss_kind == 0 {
            continue;
        }
        let bytes = enemies::authored::model_bank(stage);
        let bank = AssetBank::new(&bytes).unwrap();
        let mut game = Game::new();
        game.reset_scene(Mode::Attract, stage, 0.0);
        game.stage_ticks = game.boss_start_ticks();
        for _ in 0..=150 {
            game.update_boss();
            game.shots.fill(Shot::EMPTY);
            for exposed in [false, true] {
                game.bosses[0].left = if exposed { 0 } else { BOSS_SIDE_HP };
                game.bosses[0].right = game.bosses[0].left;
                let mut capture = Capture::default();
                game.render_combat(
                    &mut SceneBudget {
                        sink: &mut capture,
                        count: 0,
                        limit: 174,
                        camera_y: 0.0,
                        color_override: 0,
                        extra_flags: 0,
                    },
                    &bank,
                );
                let bounds = capture.0.expect("boss hull and side/core geometry");
                assert!(
                    bounds.min[2] > NEAR,
                    "stage {stage}, boss z {}, exposed {exposed}: {bounds:?}",
                    game.bosses[0].pos.z
                );
            }
        }
        crate::assert_near!(game.bosses[0].pos.z, 680.0, 1e-3);
    }
}

#[test]
fn every_obstacle_passes_the_camera_outside_its_near_rectangle() {
    // Obstacles hold their spawn x/y and scroll straight through the near
    // plane, so each mesh's box at that position must clear the union of all
    // legal camera rectangles as it crosses z = NEAR; otherwise a face would
    // be clipped while still on screen. Tumbling space rocks pitch around
    // their center, so their y extent covers the whole y/z radius.
    let mut crossings = Vec::new();
    for stage in 0..assets::SEGMENT_COUNT {
        let model_bytes = enemies::authored::model_bank(stage);
        let segment_bytes = enemies::authored::segment_bank(stage);
        let bank = AssetBank::new(&model_bytes).unwrap();
        let segment = Segment::new(&segment_bytes).unwrap();
        let orbital = segment.stage_info().theme >= assets::FIRST_ORBITAL_THEME;
        for index in 0..segment.spawn_count() {
            let spawn = segment.spawn(index);
            if !matches!(spawn.kind, assets::ROCK | assets::BUILDING) {
                continue;
            }
            let vertices: Vec<Vec3> = (0..bank.vertex_count(spawn.kind))
                .map(|i| bank.vertex(spawn.kind, i))
                .collect();
            let x = |f: fn(f32, f32) -> f32| vertices.iter().map(|v| v.x).reduce(f).unwrap();
            let (spawn_x, spawn_y) = (f32::from(spawn.x), f32::from(spawn.y));
            let mut bound = if orbital && spawn.kind == assets::ROCK {
                let radius = vertices
                    .iter()
                    .map(|v| f64::from(v.y).hypot(f64::from(v.z)).ceil() as f32)
                    .fold(f32::MIN, f32::max);
                let center = actor_center_y(spawn.kind, spawn_y, spawn.flags, &bank);
                Bounds {
                    min: [x(f32::min), center - radius, 0.0],
                    max: [x(f32::max), center + radius, 0.0],
                }
                .at(Vec3::new(spawn_x, 0.0, 0.0))
            } else {
                let y = |f: fn(f32, f32) -> f32| vertices.iter().map(|v| v.y).reduce(f).unwrap();
                Bounds {
                    min: [x(f32::min), y(f32::min), 0.0],
                    max: [x(f32::max), y(f32::max), 0.0],
                }
                .at(Vec3::new(spawn_x, spawn_y, 0.0))
            };
            bound.min[2] = NEAR;
            bound.max[2] = NEAR;
            if bound.clearance_133(CAMERA_LOW, CAMERA_HIGH) < MARGIN_133 {
                crossings.push((stage, index));
            }
        }
    }
    // Every terrestrial obstacle (including the boss stages' approach props)
    // clears the near rectangle. These orbital hazards are authored inside
    // the flight lane to be dodged or shot; the list is pinned so new art or
    // layouts cannot add more without a deliberate decision.
    assert_eq!(
        crossings,
        [
            (12, 9),
            (13, 9),
            (13, 19),
            (14, 9),
            (14, 19),
            (14, 30),
            (15, 9),
            (15, 26),
            (16, 10),
            (17, 9),
            (17, 20),
        ]
    );
}
