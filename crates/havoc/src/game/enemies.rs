//! Level-local enemy patterns. Every pattern is authored per beat: speeds in
//! world units a beat, paths as functions of the actor's age in beats, and
//! fire gates on the whole beats an age crosses.
use super::Actor;
use crate::{math::sin256, Vec3};

#[cfg(test)]
mod tests;

#[cfg(all(test, feature = "host-tools"))]
#[allow(dead_code)]
#[path = "../host.rs"]
pub(super) mod authored;

/// One tick of an enemy pattern: the actor (its age already advanced by
/// `dt` beats from `born`), the ship it targets, its slot, and its depth at
/// the tick's start. Returns the attack it fires this tick: 0 none, 1 an
/// aimed shot, 2 a fan.
pub(super) type Motion = fn(&mut Actor, &Vec3, u8, f32, f32, f32) -> u8;

/// The 50 Hz step of one beat to `actor.age`, for tests.
#[inline(always)]
#[cfg(test)]
pub(super) fn step(level: u8, actor: &mut Actor, player: &Vec3, slot: u8) -> u8 {
    let born = actor.age - 1.0;
    step_at(level, actor, player, slot, 1.0, born)
}

#[inline(always)]
#[cfg(test)]
pub(super) fn step_at(level: u8, actor: &mut Actor, player: &Vec3, slot: u8, dt: f32, born: f32) -> u8 {
    let motion: Motion = match level {
        0 => enemy_lowlands,
        1 => enemy_canyon,
        2 => enemy_fortress,
        _ => enemy_carrier,
    };
    let z = actor.pos.z;
    motion(actor, player, slot, dt, born, z)
}

/// Enemies fire only between 320 and 1400 units ahead. A gate fires on the
/// first whole beat `n` the age crosses where `gate(n)` holds, if the actor
/// was inside that window at that instant (its depth interpolated over the
/// tick from `z` at `born`), so the same shots fire at any tick length.
#[inline(always)]
fn firing(a: &Actor, z: f32, born: f32, attack: u8, gate: impl Fn(i32) -> bool) -> u8 {
    let span = a.age - born;
    for n in super::beats_crossed(born, a.age) {
        if gate(n) {
            let at = if span > 0.0 { z + (a.pos.z - z) * ((n as f32 - born) / span).clamp(0.0, 1.0) } else { a.pos.z };
            // Depths within a twentieth of a unit of an edge count as on it
            // (outside): ages and depths summed tick by tick differ that
            // little between tick lengths, and an actor exactly on the edge
            // must decide alike at every rate.
            return if at > 320.05 && at < 1399.95 { attack } else { 0 };
        }
    }
    0
}

/// `sin` of `phase` 256ths of a turn, ±256 divided by `divisor`.
#[inline(always)]
fn wave(phase: f32, divisor: f32) -> f32 {
    sin256(phase) / divisor
}

/// Steer toward `target` within ±32 of the authored lane, at up to two
/// units a beat.
#[inline(always)]
fn pursue_lane_x(actor: &mut Actor, target: f32, dt: f32) {
    let target = (target - actor.origin_x).clamp(-32.0, 32.0) + actor.origin_x;
    actor.pos.x += (target - actor.pos.x).clamp(-2.0 * dt, 2.0 * dt);
}

/// The distance a speed that changes on whole beats covers between ages
/// `born` and `now`: `speed(n)` units a beat through the beat ending at `n`.
#[inline(always)]
fn travel(born: f32, now: f32, speed: impl Fn(f32) -> f32) -> f32 {
    let mut distance = 0.0;
    let mut from = born;
    while from < now {
        let beat = (from + 1e-4).floor() + 1.0;
        let to = beat.min(now);
        distance += speed(beat) * (to - from);
        from = to;
    }
    distance
}

/// Kite patrol, Needle diver and Tracked gun.
pub(super) fn enemy_lowlands(a: &mut Actor, player: &Vec3, slot: u8, dt: f32, born: f32, z: f32) -> u8 {
    a.pos.z -= dt * if a.kind == 2 { 12.0 } else { 8.0 };
    let age = a.age;
    if a.kind == 1 {
        a.pos.x = wave(age * 2.0, 4.0) + a.origin_x;
        a.pos.y = wave(age * 4.0, 8.0) + a.origin_y;
    } else if a.kind == 2 && a.pos.z > 300.0 {
        // Weave the aim point inside the authored lane, retaining bounded
        // steering and its actual position when it commits to the approach.
        let offset = wave(age * 2.0, 8.0);
        pursue_lane_x(a, player.x + offset, dt);
        a.pos.y += (player.y - a.pos.y).clamp(-dt, dt);
    }
    // Preserve the teaching level's staggered, predictable firing rhythm.
    let slot = 17 * i32::from(slot);
    firing(a, z, born, 1, |n| (n + slot) % 65 == 0)
}

/// Razor skimmer, Gorge swooper and Cliff battery.
pub(super) fn enemy_canyon(a: &mut Actor, _player: &Vec3, _slot: u8, dt: f32, born: f32, z: f32) -> u8 {
    a.pos.z -= dt * if a.kind == 1 { 10.0 } else { 8.0 };
    let age = a.age;
    match a.kind {
        1 => {
            let travel = age.min(110.0) * 2.0;
            a.pos.x = a.origin_x + if a.origin_x < 0.0 { travel } else { -travel };
            a.pos.y = wave(age * 2.0, 8.0) + a.origin_y;
            firing(a, z, born, 1, |n| n & 127 == 64)
        }
        2 => {
            a.pos.x = wave(age * 4.0, 8.0) + a.origin_x;
            a.pos.y = wave(age * 2.0 + 64.0, 4.0) + a.origin_y;
            firing(a, z, born, 1, |n| n & 63 == 0)
        }
        _ => firing(a, z, born, 1, |n| n & 127 == 64 || n & 127 == 72),
    }
}

/// Iron gunship, Lance sentry and Citadel bunker.
pub(super) fn enemy_fortress(a: &mut Actor, _player: &Vec3, _slot: u8, dt: f32, born: f32, z: f32) -> u8 {
    let age = a.age;
    match a.kind {
        1 => {
            a.pos.z -= 6.0 * dt;
            a.pos.x = wave(age, 8.0) + a.origin_x;
            a.pos.y = wave(age + 64.0, 16.0) + a.origin_y;
            firing(a, z, born, 1, |n| n & 63 == 0)
        }
        2 => {
            // Return to the authored lane before the stationary firing hold:
            // out two units a beat from age 48 to 80, back by age 112.
            if age >= 48.0 && born <= 112.0 {
                let feint = age.clamp(48.0, 112.0);
                let travel = (if feint <= 80.0 { feint - 48.0 } else { 112.0 - feint }) * 2.0;
                a.pos.x = a.origin_x + if a.origin_x < 0.0 { travel } else { -travel };
            }
            // Advance, hold to fire, then rush: the speed changes on its beat.
            let speed = |beat: f32| if beat <= 112.0 { 8.0 } else if beat <= 152.0 { 0.0 } else { 14.0 };
            a.pos.z -= travel(born, age, speed);
            firing(a, z, born, 1, |n| n == 120 || n == 128)
        }
        _ => {
            a.pos.z -= 8.0 * dt;
            firing(a, z, born, 2, |n| n & 127 == 64)
        }
    }
}

/// Wing guard and Sting rammer. The carrier boss remains shared simulation.
pub(super) fn enemy_carrier(a: &mut Actor, player: &Vec3, _slot: u8, dt: f32, born: f32, z: f32) -> u8 {
    let age = a.age;
    let gate = |n: i32| n & 127 == 64 || n & 127 == 72;
    if a.kind == 1 {
        a.pos.z -= 8.0 * dt;
        a.pos.x = wave(age * 2.0, 8.0) + a.origin_x;
        a.pos.y = wave(age * 2.0 + 64.0, 16.0) + a.origin_y;
        firing(a, z, born, 1, gate)
    } else if a.kind == 3 {
        a.pos.z -= 8.0 * dt;
        firing(a, z, born, 1, gate)
    } else {
        a.pos.z -= 14.0 * dt;
        if a.pos.z > 500.0 {
            let offset = wave(age * 4.0, 16.0);
            pursue_lane_x(a, player.x + offset, dt);
            a.pos.y += (player.y - a.pos.y).clamp(-2.0 * dt, 2.0 * dt);
        }
        0
    }
}

/// The boss's attack on beat `beat` of the clock at `rate` beats between
/// shots: 1 on even shots, 2 (the other side) on odd ones, else 0.
#[inline(always)]
pub(super) fn boss_pulse(beat: i32, rate: u8) -> u8 {
    let phase = beat.rem_euclid(i32::from(rate) * 2);
    if phase == 0 {
        1
    } else if phase == i32::from(rate) {
        2
    } else {
        0
    }
}

#[cfg(test)]
mod pulse_tests {
    use super::boss_pulse;

    #[test]
    fn boss_pulse_alternates_sides_every_rate_beats() {
        for rate in [25u8, 40, 45, 50] {
            for beat in -1000..=70000 {
                let expected = if beat % i32::from(rate) != 0 {
                    0
                } else if (beat / i32::from(rate)).rem_euclid(2) == 0 {
                    1
                } else {
                    2
                };
                assert_eq!(boss_pulse(beat, rate), expected, "beat {beat} rate {rate}");
            }
        }
    }
}
