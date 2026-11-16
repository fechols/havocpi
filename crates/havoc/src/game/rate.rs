//! The simulation's tick rate. Every authored quantity is in the C64's 20 ms
//! "beats": speeds per beat, timers in beats, pattern periods in beats. A tick
//! advances a phase counted in twelfths of a beat: by 12 at 50 Hz (every tick
//! is one beat, and everything below reduces to the original arithmetic), by 5
//! at 120 Hz (twelve ticks are five beats).
//!
//! Motion happens every tick, a fraction of the per-beat step (`Rate::step`);
//! timers, ages and fire gates advance on the ticks where a beat completes
//! (`Rate::beat`); positions that are functions of an age are blended toward
//! the next age's by the phase (`Rate::blend`).
//!
//! A timer set between beats (a cooldown started by a press mid-beat) still
//! counts whole beats, so it lasts up to a beat less than its count: the same
//! quantisation the 50 Hz game gives a press, which it reads once a beat.
//! What is drawn from such a timer is measured from the phase it began at
//! (`Game::since`), so it never jumps on its first frame.
//!
//! None of this exists on the C64, which ticks at 50 Hz: there the rate is
//! the constant `Rate::WHOLE` and every fractional term folds away.

/// Twelfths of a beat in one beat.
pub const BEAT: u8 = 12;

/// Twelfths of a beat in one 120 Hz tick.
pub const FAST_INC: u8 = 5;

/// One tick's place in the beat: the phase before it and its length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Rate {
    /// Twelfths of a beat elapsed before this tick, 0..12.
    pub pre: u8,
    /// Twelfths of a beat this tick lasts: 12 at 50 Hz, 5 at 120 Hz.
    pub inc: u8,
}

impl Rate {
    /// A whole beat: the original 50 Hz tick.
    pub const WHOLE: Rate = Rate { pre: 0, inc: BEAT };

    /// Whether a beat completes during this tick.
    #[inline(always)]
    pub const fn beat(self) -> bool {
        self.pre + self.inc >= BEAT
    }

    /// Twelfths of a beat elapsed after this tick, 0..12.
    #[inline(always)]
    pub const fn phase(self) -> u8 {
        (self.pre + self.inc) % BEAT
    }

    /// This tick's share of a per-beat step `v`. The shares of a constant `v`
    /// sum to exactly `v` per beat, so a steady mover is where the 50 Hz game
    /// has it whenever the phase returns to zero.
    #[inline(always)]
    pub const fn step(self, v: i16) -> i16 {
        // A whole beat (every 50 Hz tick, and the C64's constant rate) takes
        // the step itself, with no arithmetic left to fold.
        if self.pre == 0 && self.inc == BEAT {
            return v;
        }
        let (p, v) = (self.pre as i32, v as i32);
        (((p + self.inc as i32) * v).div_euclid(BEAT as i32) - (p * v).div_euclid(BEAT as i32)) as i16
    }

    /// `step` for a speed that changes with the beat: `now` is the speed of
    /// the beat an age counts (the one this tick completes, if it does) and
    /// `next` the following beat's. Equal speeds give `step`.
    #[inline(always)]
    pub const fn split(self, now: i16, next: i16) -> i16 {
        if self.pre == 0 && self.inc == BEAT {
            return now;
        }
        if self.beat() {
            let (p, a, b) = (self.pre as i32, now as i32, next as i32);
            (a - (p * a).div_euclid(BEAT as i32) + (self.phase() as i32 * b).div_euclid(BEAT as i32)) as i16
        } else {
            self.step(next)
        }
    }

    /// The value between `now` (this beat's) and `next` (the next beat's) at
    /// the phase after this tick.
    #[inline(always)]
    pub const fn blend(self, now: i16, next: i16) -> i16 {
        now + ((next - now) as i32 * self.phase() as i32).div_euclid(BEAT as i32) as i16
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    /// The phases a 120 Hz game visits, in order, from zero.
    fn fast() -> impl Iterator<Item = Rate> {
        (0..).map(|tick| Rate { pre: (tick * 5 % 12) as u8, inc: 5 })
    }

    #[test]
    fn a_whole_beat_is_the_original_tick() {
        for v in [-48, -18, -2, -1, 0, 1, 2, 8, 14, 48, 1152] {
            assert_eq!(Rate::WHOLE.step(v), v);
            assert_eq!(Rate::WHOLE.blend(v, 99), v);
        }
        assert!(Rate::WHOLE.beat());
        assert_eq!(Rate::WHOLE.phase(), 0);
    }

    #[test]
    fn twelve_fast_ticks_are_five_beats() {
        assert_eq!(fast().take(12).filter(|r| r.beat()).count(), 5);
        assert_eq!(fast().nth(12).unwrap().pre, 0, "the phase returns to zero");
        for v in [-48i16, -18, -3, -2, -1, 1, 2, 6, 8, 10, 12, 14, 16, 32, 48, 704, 768] {
            let shares: Vec<i16> = fast().take(12).map(|r| r.step(v)).collect();
            assert_eq!(shares.iter().sum::<i16>(), v * 5, "{v}: five beats of travel in twelve ticks");
            let (low, high) = (shares.iter().min().unwrap(), shares.iter().max().unwrap());
            assert!(high - low <= 1, "{v}: the shares are even: {shares:?}");
        }
    }

    #[test]
    fn a_speed_that_changes_with_the_beat_changes_on_the_beat() {
        // Five beats at 8, 8, 0, 0, 14 a beat: the fast ticks travel the same 30 units, and a steady
        // speed splits as it steps.
        let speeds = [8i16, 8, 0, 0, 14, 14];
        let (mut beat, mut travelled) = (0, 0);
        for r in fast().take(12) {
            beat += r.beat() as usize;
            let (now, next) = if r.beat() { (speeds[beat - 1], speeds[beat]) } else { (speeds[beat], speeds[beat]) };
            travelled += r.split(now, next);
            assert_eq!(r.split(7, 7), r.step(7));
        }
        assert_eq!((beat, travelled), (5, 30));
        assert_eq!(Rate::WHOLE.split(8, 14), 8);
    }

    #[test]
    fn a_blend_reaches_the_next_value_as_the_beat_completes() {
        let mut seen = Vec::new();
        for r in fast().take(12) {
            seen.push(r.blend(100, 112));
        }
        // After ticks 3, 5, 8, 10 and 12 a beat has completed: the phase restarts from its remainder.
        assert_eq!(seen, [105, 110, 103, 108, 101, 106, 111, 104, 109, 102, 107, 100]);
    }
}
