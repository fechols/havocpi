//! The player's assisted flight model: havoc2's `fly_player` + `Aircraft::step`
//! behaviour, continuous in time.
//!
//! The stick sets a target velocity; the velocity follows it with a first-order
//! lag (96 ms), a soft corridor slows the ship exponentially into the arena
//! edges, the hull banks with the held stick plus its lateral acceleration (a
//! brief counter-bank while braking) and pitches with the commanded climb.
//!
//! The C64 game authored every constant per 20 ms beat; they are restated
//! here per second with the same speeds and time constants, so the model
//! flies the same course at any tick length.
use crate::math::TURN;
use crate::Vec3;

/// One C64 beat in seconds: the unit every authored rate below was made in.
const BEAT: f32 = 0.02;

/// Target speed for a held stick, units per second (havoc2 160 u/s).
pub const V_MAX_X: f32 = 3.0 / BEAT;
/// Vertical target speed, units per second (havoc2 135 u/s).
pub const V_MAX_Y: f32 = 2.75 / BEAT;
/// Afterburner steering targets: three halves of the ordinary speeds.
pub const V_BOOST_X: f32 = V_MAX_X * 1.5;
pub const V_BOOST_Y: f32 = V_MAX_Y * 1.5;
/// Sideways push while the barrel roll spins (havoc2 110 u/s).
pub const V_PUSH: f32 = 2.5 / BEAT;
/// Arena half extents.
pub const EDGE_X: f32 = 100.0;
pub const EDGE_Y: f32 = 65.0;
/// Bank saturates at ±20/256 of a turn (28°; havoc2 ±0.48 rad).
pub const BANK_MAX: f32 = 20.0 / 256.0 * TURN;
/// Bank held while the stick steers sideways: 12/256 of a turn (17°).
pub const BANK_STICK: f32 = 12.0 / 256.0 * TURN;
/// The lateral acceleration's extra bank saturates at ±8/256 of a turn, so
/// the two terms together never exceed `BANK_MAX`.
pub const BANK_ACCEL: f32 = 8.0 / 256.0 * TURN;
/// Pitch for a held climb or dive: 11/256 of a turn; negative is nose up.
pub const PITCH_MAX: f32 = 11.0 / 256.0 * TURN;
/// Extra bank per unit of lateral acceleration (units/s²): the C64's one
/// 256th of a turn per Q8 unit per beat², `TURN/256 · 256 · BEAT²`.
const BANK_PER_ACCEL: f32 = TURN * BEAT * BEAT;

/// Error remaining after one beat of each lag: the velocity closes 3/16 of
/// its error a beat, the attitude 1/4, and the wall lets the ship close 1/8
/// of its gap to the edge.
const VELOCITY_KEEP: f32 = 13.0 / 16.0;
const ATTITUDE_KEEP: f32 = 3.0 / 4.0;
const WALL_KEEP: f32 = 7.0 / 8.0;

/// Velocity and attitude of the ship; `Game::player` holds its position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flight {
    /// Units per second.
    pub vel: [f32; 2],
    /// Roll angle in radians.
    pub bank: f32,
    /// Pitch angle in radians; negative is nose up.
    pub pitch: f32,
}

impl Flight {
    pub const ZERO: Self = Self {
        vel: [0.0; 2],
        bank: 0.0,
        pitch: 0.0,
    };
}

impl Default for Flight {
    fn default() -> Self {
        Self::ZERO
    }
}

/// The share of an error a lag that keeps `keep` of it per beat leaves after
/// `dt` seconds.
#[inline(always)]
fn kept(keep: f32, dt: f32) -> f32 {
    keep.powf(dt / BEAT)
}

/// Move `value` toward `target`, keeping `keep` of the error; it lands on the
/// target once the error is below `epsilon`, so released controls settle.
#[inline(always)]
fn follow(value: f32, target: f32, keep: f32, epsilon: f32) -> f32 {
    let next = target + (value - target) * keep;
    if (next - target).abs() < epsilon { target } else { next }
}

/// One axis: the lagged velocity, the wall and the position; returns the
/// velocity change.
fn axis(position: &mut f32, velocity: &mut f32, target: f32, edge: f32, dt: f32) -> f32 {
    let before = *velocity;
    let lagged = follow(before, target, kept(VELOCITY_KEEP, dt), 1e-3);
    // havoc2's `(edge − p) × 6/s` velocity clamp: the ship decelerates
    // exponentially into the wall, closing its gap by the wall's share each
    // tick, and never crosses it.
    let share = (1.0 - kept(WALL_KEEP, dt)) / dt;
    let v = if *position >= 0.0 {
        lagged.min((edge - *position) * share)
    } else {
        lagged.max(-(edge + *position) * share)
    };
    let p = *position + v * dt;
    // Land on the wall once within a hundredth of a unit of it.
    *position = if edge - p.abs() < 0.01 { edge.copysign(p) } else { p };
    *velocity = if v.abs() < 1e-3 && target == 0.0 { 0.0 } else { v };
    *velocity - before
}

/// One tick of `dt` seconds: `bits` is the live stick plus BOOST while the
/// afterburner burst is active; `push` is the barrel roll's direction while it
/// spins (else 0). Updates `player.x/y` and `flight`.
pub fn step(player: &mut Vec3, flight: &mut Flight, bits: u8, push: i8, dt: f32) {
    use super::{BOOST, DOWN, LEFT, RIGHT, UP};
    let dx = (bits & RIGHT != 0) as i8 as f32 - (bits & LEFT != 0) as i8 as f32;
    let dy = (bits & UP != 0) as i8 as f32 - (bits & DOWN != 0) as i8 as f32;
    let boosting = bits & BOOST != 0;
    let target_x = dx * if boosting { V_BOOST_X } else { V_MAX_X } + push as f32 * V_PUSH;
    let target_y = dy * if boosting { V_BOOST_Y } else { V_MAX_Y };
    let dvx = axis(&mut player.x, &mut flight.vel[0], target_x, EDGE_X, dt);
    axis(&mut player.y, &mut flight.vel[1], target_y, EDGE_Y, dt);
    // Bank: the held stick's BANK_STICK plus a lean against the lateral
    // acceleration, clamped to ±BANK_ACCEL, which leans harder into a
    // reversal and counter-banks briefly while braking. The attitude follows
    // with a 70 ms lag.
    let accel = (-dvx / dt * BANK_PER_ACCEL).clamp(-BANK_ACCEL, BANK_ACCEL);
    let attitude = kept(ATTITUDE_KEEP, dt);
    flight.bank = follow(flight.bank, accel - dx * BANK_STICK, attitude, 1e-4);
    // Extra thrust changes speed without increasing the hull's climb angle.
    flight.pitch = follow(flight.pitch, -dy * PITCH_MAX, attitude, 1e-4);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::{BOOST, DOWN, LEFT, RIGHT, UP};

    const DT: f32 = 1.0 / 120.0;

    fn fly(player: &mut Vec3, flight: &mut Flight, inputs: impl IntoIterator<Item = (u8, i8)>) {
        for (bits, push) in inputs {
            step(player, flight, bits, push, DT);
            assert!((-EDGE_X..=EDGE_X).contains(&player.x), "{player:?} {flight:?}");
            assert!((-EDGE_Y..=EDGE_Y).contains(&player.y), "{player:?} {flight:?}");
            assert!((-BANK_MAX - 1e-4..=BANK_MAX + 1e-4).contains(&flight.bank));
            assert!((-PITCH_MAX - 1e-4..=PITCH_MAX + 1e-4).contains(&flight.pitch));
        }
    }

    #[test]
    fn random_flying_never_leaves_the_arena_and_settles_when_released() {
        let mut state = 0x2545_F491u32;
        let mut next = move || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            state >> 8
        };
        let mut player = Vec3::new(0.0, 0.0, 180.0);
        let mut flight = Flight::ZERO;
        for _ in 0..40 {
            // Held gestures of random length, including rolls into the walls.
            let bits = (next() & (15 | BOOST as u32)) as u8;
            let push = [0i8, 1, -1, 0][(next() % 4) as usize];
            let length = 1 + next() % 216;
            fly(&mut player, &mut flight, (0..length).map(|_| (bits, push)));
        }
        fly(&mut player, &mut flight, (0..480).map(|_| (0, 0)));
        assert_eq!((flight.vel, flight.bank, flight.pitch), ([0.0, 0.0], 0.0, 0.0));
    }

    #[test]
    fn mirrored_sticks_fly_mirrored_courses() {
        let mut a = (Vec3::new(0.0, 0.0, 180.0), Flight::ZERO);
        let mut b = a;
        for tick in 0..720 {
            let (bits, mirror) = match tick {
                0..=143 => (RIGHT | UP, LEFT | DOWN),
                144..=239 => (0, 0),
                240..=479 => (LEFT, RIGHT),
                _ => (UP, DOWN),
            };
            let push = if (24..84).contains(&tick) { 1 } else { 0 };
            fly(&mut a.0, &mut a.1, [(bits, push)]);
            fly(&mut b.0, &mut b.1, [(mirror, -push)]);
            assert!((a.0.x + b.0.x).abs() < 1e-3, "tick {tick}: {:?} {:?}", a.0, b.0);
            assert!((a.0.y + b.0.y).abs() < 1e-3, "tick {tick}: {:?} {:?}", a.0, b.0);
            assert!((a.1.bank + b.1.bank).abs() < 1e-4);
            assert!((a.1.pitch + b.1.pitch).abs() < 1e-4);
        }
    }

    #[test]
    fn a_held_stick_banks_into_the_turn_holds_it_and_banks_back_when_released() {
        // From the left edge, so the right wall never brakes the turn.
        let mut player = Vec3::new(-95.0, 0.0, 180.0);
        let mut flight = Flight::ZERO;
        let mut peak = 0.0f32;
        for tick in 0..132 {
            step(&mut player, &mut flight, RIGHT, 0, DT);
            peak = peak.min(flight.bank);
            if tick == 13 {
                // About one rendered frame at 9 FPS.
                assert!(flight.bank <= -BANK_STICK, "bank after a frame {flight:?}");
                assert!(flight.vel[0] * 3.0 >= V_MAX_X * 2.0, "speed after a frame {flight:?}");
            }
        }
        assert!(peak <= -18.0 / 256.0 * TURN, "peak bank {peak}");
        assert!((flight.bank + BANK_STICK).abs() < 1e-3, "holds the stick's bank: {flight:?}");
        assert!((flight.vel[0] - V_MAX_X).abs() < 1e-2);
        let mut counter = 0.0f32;
        for _ in 0..20 {
            step(&mut player, &mut flight, 0, 0, DT);
            counter = counter.max(flight.bank);
        }
        assert!(counter >= 4.0 / 256.0 * TURN, "banks the other way while braking: {counter}");
        for _ in 0..120 {
            step(&mut player, &mut flight, 0, 0, DT);
        }
        assert_eq!((flight.vel[0], flight.bank, flight.pitch), (0.0, 0.0, 0.0));
    }

    #[test]
    fn boost_accelerates_both_axes_and_releasing_it_smoothly_returns_to_cruise() {
        let mut normal = (Vec3::new(0.0, 0.0, 180.0), Flight::ZERO);
        let mut boosted = normal;
        for _ in 0..24 {
            step(&mut normal.0, &mut normal.1, RIGHT | UP, 0, DT);
            step(&mut boosted.0, &mut boosted.1, RIGHT | UP | BOOST, 0, DT);
        }
        for axis in 0..2 {
            assert!((boosted.1.vel[axis] * 2.0 - normal.1.vel[axis] * 3.0).abs() < 0.1);
        }
        assert!(boosted.0.x > normal.0.x && boosted.0.y > normal.0.y);
        assert_eq!(boosted.1.pitch, normal.1.pitch);

        let mut player = Vec3::new(-90.0, 0.0, 180.0);
        let mut flight = Flight { vel: [V_BOOST_X, 0.0], ..Flight::ZERO };
        step(&mut player, &mut flight, RIGHT, 0, DT);
        assert!(flight.vel[0] > V_MAX_X && flight.vel[0] < V_BOOST_X);
        fly(&mut player, &mut flight, (0..480).map(|_| (0, 0)));
        assert_eq!(flight.vel, [0.0, 0.0]);
    }

    #[test]
    fn boost_preserves_pitch_limits_and_roll_push_without_a_stick_command() {
        for bits in [UP, DOWN] {
            let mut normal = (Vec3::new(0.0, 0.0, 180.0), Flight::ZERO);
            let mut boosted = normal;
            for _ in 0..480 {
                fly(&mut normal.0, &mut normal.1, [(bits, 0)]);
                fly(&mut boosted.0, &mut boosted.1, [(bits | BOOST, 0)]);
                assert_eq!(boosted.1.pitch, normal.1.pitch);
            }
            assert_eq!(boosted.1.pitch.abs(), PITCH_MAX);
        }
        for push in [-1, 0, 1] {
            let mut normal = (Vec3::new(0.0, 0.0, 180.0), Flight::ZERO);
            let mut boosted = normal;
            fly(&mut normal.0, &mut normal.1, (0..120).map(|_| (0, push)));
            fly(&mut boosted.0, &mut boosted.1, (0..120).map(|_| (BOOST, push)));
            assert_eq!(normal, boosted);
        }
    }

    #[test]
    fn the_course_does_not_depend_on_the_tick_length() {
        // Half a second of steering, then release: at 50, 60, 120 and 144 Hz.
        let course = |hz: u32| {
            let mut player = Vec3::new(0.0, 0.0, 180.0);
            let mut flight = Flight::ZERO;
            let dt = 1.0 / hz as f32;
            for tick in 0..hz {
                step(&mut player, &mut flight, if tick < hz / 2 { RIGHT | UP } else { 0 }, 0, dt);
            }
            (player, flight)
        };
        let (reference, attitude) = course(120);
        for hz in [50, 60, 144] {
            let (player, flight) = course(hz);
            assert!((player.x - reference.x).abs() < 1.5, "{hz} Hz: {player:?} vs {reference:?}");
            assert!((player.y - reference.y).abs() < 1.5, "{hz} Hz: {player:?} vs {reference:?}");
            assert!((flight.bank - attitude.bank).abs() < 0.02, "{hz} Hz bank");
        }
    }

    #[test]
    fn the_wall_stops_the_ship_on_the_edge() {
        let mut player = Vec3::new(0.0, 0.0, 180.0);
        let mut flight = Flight::ZERO;
        fly(&mut player, &mut flight, (0..600).map(|_| (LEFT | UP, 0)));
        assert_eq!((player.x, player.y), (-EDGE_X, EDGE_Y));
    }
}
