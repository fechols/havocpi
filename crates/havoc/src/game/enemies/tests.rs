use super::{step, Actor};
use crate::{assert_near, assert_vec_near, Vec3};
use std::vec::Vec;

const PLAYER: Vec3 = Vec3::new(0.0, 0.0, 180.0);

/// Slack for an f32 path that should land on a whole-unit landmark.
const EPS: f32 = 1e-3;

fn actor(kind: u8, x: f32, y: f32, z: f32) -> Actor {
    Actor {
        pos: Vec3::new(x, y, z),
        origin_x: x,
        origin_y: y,
        age: 0.0,
        kind,
        hp: 3,
        flags: 1,
        approach_speed: 8.0,
    }
}

fn pose(level: u8, kind: u8, age: u16) -> Vec3 {
    let mut a = actor(kind, 0.0, 0.0, 10_000.0);
    a.age = f32::from(age);
    step(level, &mut a, &PLAYER, 0);
    a.pos
}

#[test]
fn harmonic_paths_have_distinct_turns_and_crossings() {
    // Quarter-cycle landmarks distinguish a figure-eight, a swoop, and ellipses.
    // The eighth-turn landmarks are 64·sin 45° = 45.255 now that the paths use
    // a continuous sine (the integer table truncated them to 45).
    const D: f32 = 45.254_834;
    for (level, kind, age, x, y) in [
        (0, 1, 16, D, 32.0),
        (0, 1, 32, 64.0, 0.0),
        (0, 1, 64, 0.0, 0.0),
        (0, 1, 96, -64.0, 0.0),
        (1, 2, 16, 32.0, D),
        (1, 2, 48, -32.0, -D),
        (1, 2, 64, 0.0, -64.0),
        (2, 1, 0, 0.0, 16.0),
        (2, 1, 64, 32.0, 0.0),
        (2, 1, 128, 0.0, -16.0),
        (2, 1, 192, -32.0, 0.0),
        (3, 1, 0, 0.0, 16.0),
        (3, 1, 32, 32.0, 0.0),
        (3, 1, 64, 0.0, -16.0),
        (3, 1, 96, -32.0, 0.0),
    ] {
        let p = pose(level, kind, age);
        assert_near!(p.x, x, EPS, "x: level {level}, kind {kind}, age {age}");
        assert_near!(p.y, y, EPS, "y: level {level}, kind {kind}, age {age}");
    }
}

#[test]
fn harmonic_paths_stay_bounded_and_repeat_without_phase_wrap_jumps() {
    for (level, kind, width, height, period, max_dx, max_dy) in [
        (0, 1, 64.0f32, 32.0f32, 128usize, 4.0f32, 4.0f32),
        (1, 2, 32.0, 64.0, 128, 4.0, 4.0),
        (2, 1, 32.0, 16.0, 256, 1.0, 1.0),
        (3, 1, 32.0, 16.0, 128, 2.0, 1.0),
    ] {
        let positions: Vec<_> = (0..=512).map(|age| pose(level, kind, age)).collect();
        let extrema = positions
            .iter()
            .fold((f32::MAX, f32::MIN, f32::MAX, f32::MIN), |b, p| {
                (b.0.min(p.x), b.1.max(p.x), b.2.min(p.y), b.3.max(p.y))
            });
        assert_near!(extrema.0, -width, EPS, "min x: level {level}");
        assert_near!(extrema.1, width, EPS, "max x: level {level}");
        assert_near!(extrema.2, -height, EPS, "min y: level {level}");
        assert_near!(extrema.3, height, EPS, "max y: level {level}");
        for (age, pair) in positions.windows(2).enumerate() {
            assert!(
                (pair[1].x - pair[0].x).abs() <= max_dx,
                "x jump: level {level}, age {age}"
            );
            assert!(
                (pair[1].y - pair[0].y).abs() <= max_dy,
                "y jump: level {level}, age {age}"
            );
        }
        // The f32 sine of a phase several turns out may differ by a few
        // thousandths of a unit from the first turn's.
        for age in period..positions.len() {
            assert_vec_near!(
                positions[age],
                positions[age - period],
                1e-2,
                "period: level {level}, age {age}"
            );
        }
    }
}

#[test]
fn skimmers_cross_once_while_their_vertical_weave_continues() {
    for origin in [-110.0f32, 110.0] {
        let mut a = actor(1, origin, 13.0, 4000.0);
        let mut previous = a.pos;
        let mut low = f32::MAX;
        let mut high = f32::MIN;
        for age in 1..=256u16 {
            a.age = f32::from(age);
            step(1, &mut a, &PLAYER, 0);
            let dx = a.pos.x - previous.x;
            assert_eq!(
                dx,
                if age > 110 {
                    0.0
                } else if origin < 0.0 {
                    2.0
                } else {
                    -2.0
                }
            );
            assert!((a.pos.y - previous.y).abs() <= 2.0);
            assert_eq!(a.pos.z, 4000.0 - f32::from(age) * 10.0);
            low = low.min(a.pos.y);
            high = high.max(a.pos.y);
            if age >= 110 {
                assert_eq!(a.pos.x, -origin);
            }
            previous = a.pos;
        }
        assert_near!(low, 13.0 - 32.0, EPS);
        assert_near!(high, 13.0 + 32.0, EPS);
    }
}

#[test]
fn sentries_feint_inward_then_return_before_holding_and_rushing() {
    for origin in [-70.0f32, -60.0, 60.0, 70.0] {
        let mut a = actor(2, origin, 25.0, 1800.0);
        let mut previous_x = origin;
        for age in 1..=180u16 {
            a.age = f32::from(age);
            step(2, &mut a, &PLAYER, 0);
            assert!((a.pos.x - previous_x).abs() <= 2.0, "age {age}");
            assert_eq!(a.pos.y, 25.0);
            if let Some((_, offset, z)) = [
                (48, 0.0f32, 1416.0f32),
                (49, 2.0, 1408.0),
                (80, 64.0, 1160.0),
                (81, 62.0, 1152.0),
                (111, 2.0, 912.0),
                (112, 0.0, 904.0),
                (113, 0.0, 904.0),
                (120, 0.0, 904.0),
                (128, 0.0, 904.0),
                (152, 0.0, 904.0),
                (153, 0.0, 890.0),
            ]
            .iter()
            .find(|&&(sample, _, _)| sample == age)
            {
                assert_eq!(
                    a.pos.x,
                    origin + if origin < 0.0 { *offset } else { -*offset }
                );
                assert_eq!(a.pos.z, *z);
            }
            if age <= 48 || age >= 112 {
                assert_eq!(a.pos.x, origin);
            }
            previous_x = a.pos.x;
        }
    }
}

#[test]
fn absolute_paths_use_elapsed_age_and_spawn_origin_without_accumulating_drift() {
    for (level, kind) in [(0, 1), (1, 1), (1, 2), (2, 1), (2, 2), (3, 1)] {
        let mut continuous = actor(kind, -70.0, 25.0, 10_000.0);
        for age in 1..=512u16 {
            continuous.age = f32::from(age);
            step(level, &mut continuous, &PLAYER, 0);
            if [49, 80, 112, 127, 128, 255, 256, 257, 512].contains(&age) {
                let mut late = actor(kind, -70.0, 25.0, 1800.0);
                late.age = f32::from(age);
                step(level, &mut late, &PLAYER, 0);
                assert_eq!(
                    (late.pos.x, late.pos.y),
                    (continuous.pos.x, continuous.pos.y),
                    "level {level}, kind {kind}, age {age}"
                );
                assert_eq!((late.origin_x, late.origin_y, late.flags), (-70.0, 25.0, 1));
            }
        }
    }
}

#[test]
fn pursuing_enemies_weave_at_distinct_rates_without_losing_their_speed_caps() {
    for (level, amplitude, quarter, vertical_cap) in [(0, 32.0f32, 32u16, 1.0f32), (3, 16.0, 16, 2.0)] {
        let mut centered = actor(2, 0.0, 0.0, 6000.0);
        let mut moving = actor(2, -80.0, 25.0, 6000.0);
        for age in 1..=256u16 {
            centered.age = f32::from(age);
            step(level, &mut centered, &PLAYER, 0);
            if age == quarter || age == quarter * 3 {
                assert_near!(
                    centered.pos.x,
                    if age == quarter { amplitude } else { -amplitude },
                    EPS,
                    "level {level}, age {age}"
                );
            }
            if age % (quarter * 2) == 0 {
                assert_near!(centered.pos.x, 0.0, EPS, "level {level}, age {age}");
            }
            assert!((-amplitude - EPS..=amplitude + EPS).contains(&centered.pos.x));
            assert_eq!(centered.pos.y, 0.0);

            let player = Vec3::new(
                if age / 37 % 2 == 0 { 100.0 } else { -100.0 },
                if age / 29 % 2 == 0 { -65.0 } else { 65.0 },
                180.0,
            );
            let previous = moving.pos;
            moving.age = f32::from(age);
            step(level, &mut moving, &player, 0);
            assert!((moving.pos.x - previous.x).abs() <= 2.0 + 1e-4);
            assert!((moving.pos.y - previous.y).abs() <= vertical_cap + 1e-4);
            assert_eq!(
                (moving.origin_x, moving.origin_y, moving.flags),
                (-80.0, 25.0, 1)
            );
        }
    }
}

#[test]
fn pursuing_enemies_stay_in_authored_lanes_for_every_player_extreme() {
    for level in [0, 3] {
        for origin in [-149.0f32, -80.0, 80.0, 149.0] {
            let mut a = actor(2, origin, 25.0, 20_000.0);
            for age in 1..=512u16 {
                let player = Vec3::new(
                    if age / 37 % 2 == 0 { 100.0 } else { -100.0 },
                    if age / 29 % 2 == 0 { -65.0 } else { 65.0 },
                    180.0,
                );
                let before = a.pos;
                a.age = f32::from(age);
                step(level, &mut a, &player, 0);
                assert!((origin - 32.0 - EPS..=origin + 32.0 + EPS).contains(&a.pos.x));
                assert!((a.pos.x - before.x).abs() <= 2.0 + 1e-4);
                let cap = if level == 0 { 1.0 } else { 2.0 };
                assert!((a.pos.y - before.y).abs() <= cap + 1e-4);
            }
            // Holding across the arena reaches the lane's inward edge without
            // pulling the enemy toward the camera's central passage.
            let player = Vec3::new(-origin.signum() * 100.0, 0.0, 180.0);
            for age in 513..=576u16 {
                a.age = f32::from(age);
                step(level, &mut a, &player, 0);
            }
            assert_near!(a.pos.x, origin - origin.signum() * 32.0, EPS);
            assert_eq!((a.origin_x, a.origin_y), (origin, 25.0));
        }
    }
}

#[test]
fn pursuit_uses_late_age_but_commits_at_the_existing_depth_boundaries() {
    for (level, speed, boundary, last_tracking_age, crest_age) in
        [(0, 12.0f32, 300.0f32, 124u16, 32.0f32), (3, 14.0, 500.0, 92, 16.0)]
    {
        // A late-age enemy follows the current phase immediately, rather than
        // restarting the weave or replacing its position with the spawn origin.
        let mut late = actor(2, 0.0, 0.0, 900.0);
        late.pos.x = 0.0;
        late.age = crest_age;
        step(level, &mut late, &PLAYER, 0);
        assert_eq!(late.pos.x, 2.0);

        let mut a = actor(2, 0.0, 0.0, 1800.0);
        for age in 1..=last_tracking_age {
            a.age = f32::from(age);
            step(level, &mut a, &PLAYER, 0);
        }
        assert!(a.pos.z > boundary);
        let committed = (a.pos.x, a.pos.y);
        let fleeing = Vec3::new(100.0, 65.0, 180.0);
        for age in last_tracking_age + 1..=last_tracking_age + 12 {
            a.age = f32::from(age);
            step(level, &mut a, &fleeing, 0);
            assert!(a.pos.z <= boundary);
            assert_eq!((a.pos.x, a.pos.y), committed, "level {level}, age {age}");
            assert_eq!(a.pos.z, 1800.0 - f32::from(age) * speed);
        }

        // Check the strict comparison even when a late spawn lands exactly on it.
        let mut edge = actor(2, -80.0, -25.0, boundary + speed);
        edge.age = 16.0;
        step(level, &mut edge, &fleeing, 0);
        assert_eq!((edge.pos.x, edge.pos.y, edge.pos.z), (-80.0, -25.0, boundary));
        edge.pos.z = boundary + speed + 1.0;
        step(level, &mut edge, &fleeing, 0);
        assert_eq!(
            (edge.pos.x, edge.pos.y),
            (-78.0, -25.0 + if level == 0 { 1.0 } else { 2.0 })
        );
    }
}

#[test]
fn every_roster_retains_its_firing_schedule_and_depth_gate() {
    for level in 0..4 {
        for kind in 1..=3 {
            for slot in [0, 1, 11] {
                let mut a = actor(kind, -70.0, 25.0, 1800.0);
                let mut actual = Vec::new();
                for age in 1..=220u16 {
                    a.age = f32::from(age);
                    let fire = step(level, &mut a, &PLAYER, slot);
                    if fire != 0 {
                        actual.push((age, fire));
                    }
                }
                // These are the established first-220-tick schedules from a
                // normal spawn, including attacks suppressed by the depth gate.
                let expected: &[(u16, u8)] = match (level, kind, slot) {
                    (0, 2, 0) => &[(65, 1)],
                    (0, 2, 1) => &[(48, 1), (113, 1)],
                    (0, 2, 11) => &[(73, 1)],
                    (0, _, 0) => &[(65, 1), (130, 1)],
                    (0, _, 1) => &[(113, 1), (178, 1)],
                    (0, _, 11) => &[(73, 1), (138, 1)],
                    (1, 1, _) => &[(64, 1)],
                    (1, 2, _) => &[(64, 1), (128, 1)],
                    (1, 3, _) | (3, 1 | 3, _) => &[(64, 1), (72, 1)],
                    (2, 1, _) => &[(128, 1), (192, 1)],
                    (2, 2, _) => &[(120, 1), (128, 1)],
                    (2, 3, _) => &[(64, 2)],
                    (3, 2, _) => &[],
                    _ => unreachable!(),
                };
                assert_eq!(actual, expected, "level {level}, kind {kind}, slot {slot}");
            }
        }
    }
}
