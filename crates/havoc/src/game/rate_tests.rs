//! The 120 Hz game against the 50 Hz game: the same scenario run at both
//! rates and compared every tenth of a second, where both have completed a
//! whole number of beats (five) and of ticks (five and twelve).
use super::tests::{empty_segment, test_bank};
use super::*;
use std::println;
use std::vec::Vec;

/// One game at one rate, stepped a tenth of a second at a time.
struct Run {
    game: Game,
    hz: u32,
    tick: u32,
    authored: bool,
    /// Sounds heard so far, by effect.
    heard: [u32; crate::audio::EFFECT_COUNT],
}

impl Run {
    fn new(hz: u32, stage: u8, authored: bool) -> Run {
        let mut game = Game::new();
        game.set_tick_hz(hz);
        game.reset_scene(Mode::Playing, stage, 0);
        Run { game, hz, tick: 0, authored, heard: [0; crate::audio::EFFECT_COUNT] }
    }

    /// A tenth of a second with `bits` held; `shielded` keeps the ship from
    /// harm, so a hit landing a tick apart cannot send the two runs down
    /// different paths.
    fn advance(&mut self, bits: u8, shielded: bool) {
        for _ in 0..self.hz / 10 {
            self.step(bits, shielded);
        }
    }

    /// One tick.
    fn step(&mut self, bits: u8, shielded: bool) {
        self.tick += 1;
        if shielded {
            self.game.invulnerability = 200;
        }
        self.game.sample_input(InputSample { bits, pressed: 0, ms: (self.tick * 1000 / self.hz) as u16 });
        let stage = self.game.stage_id;
        let bytes = if self.authored { enemies::authored::segment_bank(stage) } else { empty_segment(stage) };
        self.game.tick(&Segment::new(&bytes).unwrap(), &test_bank(stage));
        while let Some(event) = self.game.pop_audio() {
            self.heard[event.effect as usize] += 1;
        }
    }

    /// The rail's exact position, in twelfths of a unit.
    fn rail(&self) -> u32 {
        self.game.stage_ticks as u32 * rate::BEAT as u32 + self.game.rail_fine() as u32
    }
}

fn pair(stage: u8, authored: bool) -> (Run, Run) {
    (Run::new(50, stage, authored), Run::new(120, stage, authored))
}

#[test]
fn the_phase_returns_to_zero_every_tenth_of_a_second() {
    let (mut slow, mut fast) = pair(0, false);
    for _ in 0..30 {
        slow.advance(0, true);
        fast.advance(0, true);
        assert_eq!((slow.game.phase(), fast.game.phase()), (0, 0));
        assert_eq!(slow.game.ticks, fast.game.ticks, "the same beats have passed");
    }
    assert_eq!((slow.tick, fast.tick), (150, 360));
}

/// A stage is still seventy-five seconds and a crossing eight, to the tenth.
#[test]
fn stages_and_crossings_keep_their_length() {
    let (mut slow, mut fast) = pair(0, false);
    let mut entered = [None; 2];
    let mut arrived = [None; 2];
    for tenth in 1..=840u32 {
        for (i, run) in [&mut slow, &mut fast].into_iter().enumerate() {
            run.advance(0, true);
            if entered[i].is_none() && run.game.mode == Mode::Transition {
                entered[i] = Some(tenth);
            }
            if arrived[i].is_none() && run.game.stage_id == 1 {
                arrived[i] = Some(tenth);
            }
        }
        assert_eq!(slow.game.stage_ticks, fast.game.stage_ticks, "the rail at {tenth} tenths");
        assert_eq!(slow.game.transition_ticks, fast.game.transition_ticks, "the crossing at {tenth} tenths");
    }
    assert_eq!(entered, [Some(750); 2], "seventy-five seconds of stage");
    assert_eq!(arrived, [Some(830); 2], "eight seconds of crossing");
}

/// The authored encounters arrive on the same beats, fly the same paths and
/// fire the same number of shots.
#[test]
fn enemies_keep_their_paths_and_their_fire() {
    let mut worst = [0i16; 3];
    for stage in [0u8, 2, 5, 9, 13] {
        let (mut slow, mut fast) = pair(stage, true);
        let mut out_of_step = 0;
        let mut compared = 0;
        for tenth in 1..=400u32 {
            slow.advance(0, true);
            fast.advance(0, true);
            assert_eq!(slow.game.stage_ticks, fast.game.stage_ticks);
            for slot in 0..ACTORS {
                let (a, b) = (slow.game.actors[slot], fast.game.actors[slot]);
                // A ram or a retirement may fall a tick apart: a slot may
                // briefly hold an actor in one run only.
                if a.kind != b.kind {
                    out_of_step += 1;
                    continue;
                }
                if a.kind == 0 {
                    continue;
                }
                compared += 1;
                assert_eq!(a.age, b.age, "stage {stage}, slot {slot} at {tenth} tenths: the same beats old");
                for (axis, (p, q)) in [(a.pos.x, b.pos.x), (a.pos.y, b.pos.y), (a.pos.z, b.pos.z)].into_iter().enumerate() {
                    worst[axis] = worst[axis].max((p - q).abs());
                }
            }
            let fired = |run: &Run| run.heard[Effect::EnemyFire as usize] as i64;
            assert!((fired(&slow) - fired(&fast)).abs() <= 1, "stage {stage} at {tenth} tenths: {} and {} shots", fired(&slow), fired(&fast));
        }
        assert!(compared > 500, "stage {stage}: {compared} actor comparisons");
        assert!(out_of_step * 100 <= compared, "stage {stage}: {out_of_step} of {compared} slots out of step");
        assert_eq!(slow.heard[Effect::EnemyFire as usize], fast.heard[Effect::EnemyFire as usize], "stage {stage}: shots fired in forty seconds");
        assert!(slow.heard[Effect::EnemyFire as usize] > 10);
    }
    println!("enemy positions differ by at most {worst:?} (x, y, z)");
    assert!(worst.iter().all(|&apart| apart <= 1), "{worst:?}");
}

/// Held fire is still ten shots a second, a boost two seconds of double
/// speed and four of cooldown, a roll half a second.
#[test]
fn weapons_boost_and_roll_keep_their_timing() {
    let (mut slow, mut fast) = pair(0, false);
    for _ in 0..50 {
        slow.advance(FIRE, true);
        fast.advance(FIRE, true);
    }
    let shots = |run: &Run| run.heard[Effect::Fire as usize];
    assert_eq!(shots(&slow), 50, "five seconds of held fire at 50 Hz");
    assert!(shots(&fast).abs_diff(50) <= 1, "{} shots at 120 Hz", shots(&fast));

    let (mut slow, mut fast) = pair(0, false);
    let mut active = [0u32; 2];
    for tenth in 0..80u32 {
        let bits = if tenth == 0 { BOOST } else { 0 };
        for (i, run) in [&mut slow, &mut fast].into_iter().enumerate() {
            run.advance(bits, true);
            active[i] += run.game.boost_active() as u32;
        }
        assert!(slow.game.stage_ticks.abs_diff(fast.game.stage_ticks) <= 1, "the rail at {tenth} tenths of a boost");
        assert!(slow.game.boost_cycle.abs_diff(fast.game.boost_cycle) <= 1);
    }
    assert_eq!(active[0], 20, "two seconds of afterburner at 50 Hz");
    assert!(active[1].abs_diff(20) <= 1, "{} tenths at 120 Hz", active[1]);
    assert_eq!((slow.game.boost_cycle, fast.game.boost_cycle), (0, 0), "ready again after six seconds");

    // A double tap to the right: the roll spins for twenty-five beats.
    let (mut slow, mut fast) = pair(0, false);
    let mut rolling = [0u32; 2];
    for tenth in 0..15u32 {
        let bits = if tenth == 1 || tenth == 3 { RIGHT } else { 0 };
        for (i, run) in [&mut slow, &mut fast].into_iter().enumerate() {
            run.advance(bits, true);
            rolling[i] += (run.game.roll_ticks > 0) as u32;
        }
    }
    assert!(rolling[0] >= 4 && rolling[0].abs_diff(rolling[1]) <= 1, "{rolling:?} tenths of roll");
}

/// The 120 Hz flight model has the 50 Hz one's speeds, limits and time
/// constants: under the same stick the two ships stay within a few units of
/// each other and come to rest on the same spots.
#[test]
fn the_ship_flies_the_same_course() {
    let script: [(u8, u32); 9] = [(RIGHT, 12), (0, 8), (LEFT | UP, 15), (0, 6), (RIGHT | DOWN, 40), (0, 10), (LEFT, 50), (UP, 30), (0, 10)];
    let (mut slow, mut fast) = pair(0, false);
    let (mut worst, mut worst_speed) = (0i16, 0i16);
    let mut track = Vec::new();
    for (bits, tenths) in script {
        for _ in 0..tenths {
            slow.advance(bits, true);
            fast.advance(bits, true);
            let (a, b) = (slow.game.player, fast.game.player);
            worst = worst.max((a.x - b.x).abs()).max((a.y - b.y).abs());
            worst_speed = worst_speed.max((slow.game.flight.vel[0] - fast.game.flight.vel[0]).abs()).max((slow.game.flight.vel[1] - fast.game.flight.vel[1]).abs());
            track.push((a.x, b.x, a.y, b.y));
        }
        if bits == 0 || tenths >= 30 {
            assert_eq!(slow.game.flight.vel, fast.game.flight.vel, "settled after {bits:#x} for {tenths} tenths");
        }
    }
    println!("the ships differ by at most {worst} units and {worst_speed} Q8 of speed");
    assert_eq!((slow.game.player.x, slow.game.player.y), (-100, 65), "the 50 Hz ship rests in the corner");
    assert_eq!((fast.game.player.x, fast.game.player.y), (-100, 65), "and so does the 120 Hz ship");
    assert!(worst <= 2, "{worst} units apart: {track:?}");
}

/// The 120 Hz ship answers the stick within one tick.
#[test]
fn the_fast_ship_moves_on_the_first_tick() {
    let mut run = Run::new(120, 0, false);
    run.advance(0, true);
    let before = run.game.flight;
    run.tick += 1;
    run.game.sample_input(InputSample { bits: RIGHT, pressed: 0, ms: (run.tick * 1000 / 120) as u16 });
    let bytes = empty_segment(0);
    run.game.tick(&Segment::new(&bytes).unwrap(), &test_bank(0));
    assert!(run.game.flight.vel[0] > before.vel[0], "velocity follows the stick 8 ms later");
}

/// A boss arrives at the same rail distance, closes at the same speed and
/// keeps its attack cadence.
#[test]
fn bosses_arrive_and_fire_on_time() {
    for stage in [3u8, 7, 11, 16] {
        let (mut slow, mut fast) = pair(stage, true);
        for run in [&mut slow, &mut fast] {
            let start = run.game.boss_start_ticks();
            run.game.reset_scene(Mode::Playing, stage, start - 20);
        }
        let mut started = [None; 2];
        for tenth in 1..=300u32 {
            for (i, run) in [&mut slow, &mut fast].into_iter().enumerate() {
                run.advance(0, true);
                if started[i].is_none() && run.game.boss_started {
                    started[i] = Some(tenth);
                }
            }
            let (a, b) = (slow.game.bosses[0].pos, fast.game.bosses[0].pos);
            assert_eq!((a.x, a.y, a.z), (b.x, b.y, b.z), "stage {stage}: the boss at {tenth} tenths");
            let fired = |run: &Run| run.heard[Effect::EnemyFire as usize] as i64;
            assert!((fired(&slow) - fired(&fast)).abs() <= 1, "stage {stage} at {tenth} tenths");
        }
        assert_eq!(started[0], started[1], "stage {stage}: the arrival");
        assert!(started[0].is_some() && slow.game.bosses[0].pos.z == 680, "stage {stage}: the boss is parked");
        assert_eq!(slow.heard[Effect::EnemyFire as usize], fast.heard[Effect::EnemyFire as usize], "stage {stage}: shots in thirty seconds");
        assert!(slow.heard[Effect::EnemyFire as usize] > 10);
    }
}

/// The Gate Guardian's split takes a second at either rate and lands its
/// halves on the same spots.
#[test]
fn the_guardian_splits_in_a_second() {
    let (mut slow, mut fast) = pair(17, false);
    for run in [&mut slow, &mut fast] {
        let start = run.game.boss_start_ticks();
        run.game.reset_scene(Mode::Playing, 17, start);
        for _ in 0..40 {
            run.advance(0, true);
        }
        run.game.begin_boss_split();
        assert_eq!(run.game.boss_split_ticks, 50);
        for _ in 0..9 {
            run.advance(0, true);
            assert!(run.game.boss_split_ticks > 0, "still splitting after under a second");
        }
        run.advance(0, true);
        assert_eq!(run.game.boss_split_ticks, 0, "one second");
    }
    for i in 0..2 {
        let (a, b) = (slow.game.bosses[i].pos, fast.game.bosses[i].pos);
        assert_eq!((a.x, a.y, a.z), (b.x, b.y, b.z), "child {i}");
    }
    assert_ne!(slow.game.bosses[0].pos.x, slow.game.bosses[1].pos.x);
}

/// The rail stands still through the Guardian's split, and so does the
/// scenery drawn from it: no fraction cycles while the whole units wait.
#[test]
fn the_rail_and_its_scenery_stand_still_through_a_split() {
    let mut run = Run::new(120, 17, false);
    let start = run.game.boss_start_ticks();
    run.game.reset_scene(Mode::Playing, 17, start);
    for _ in 0..7 {
        // Leave the rail between whole units.
        run.step(0, true);
    }
    assert_ne!(run.game.rail_fraction(), 0, "the rail is between units");
    run.game.begin_boss_split();
    let held = (run.game.stage_ticks, run.game.rail_fraction(), run.game.scenery_ticks());
    while run.game.boss_split_ticks != 0 {
        run.step(0, true);
        assert_eq!((run.game.stage_ticks, run.game.rail_fraction(), run.game.scenery_ticks()), held);
    }
    run.step(0, true);
    assert!(run.rail() > held.0 as u32 * 12 + held.1 as u32, "and moves on after it");
}

/// A boost that starts or ends between beats changes the rail's speed from
/// that tick: every tick moves it exactly one tick's travel, five twelfths
/// of a unit or ten, never a jump.
#[test]
fn a_boost_between_beats_neither_jumps_nor_overshoots() {
    for offset in 0..12u32 {
        let mut run = Run::new(120, 0, false);
        for _ in 0..offset {
            run.step(0, true);
        }
        run.step(BOOST, true);
        let (mut before, mut boosted) = (run.rail(), 0);
        for _ in 0..2000 {
            run.step(0, true);
            let moved = run.rail() - before;
            let expected = if run.game.boost_active() { 10 } else { 5 };
            assert_eq!(moved, expected, "boost pressed {offset} ticks in");
            assert_eq!(run.game.rail_fraction(), run.game.rail_fine());
            boosted += run.game.boost_active() as u32;
            before = run.rail();
        }
        assert!(boosted.abs_diff(240) <= 3, "two seconds of afterburner: {boosted} ticks");
    }
}

/// Under boost the rail crosses encounter distances between beats; the
/// encounters still spawn on the beat (`actor_rate` asserts it), so they are
/// as old and as far along as at 50 Hz. Compared while the afterburner
/// burns: its end is counted in whole beats and may fall a few twelfths
/// apart at the two rates (`rate`).
#[test]
fn boosted_encounters_spawn_on_the_beat() {
    let mut compared = 0;
    for stage in [0u8, 5, 9] {
        for start in (0..3600u16).step_by(150) {
            let (mut slow, mut fast) = pair(stage, true);
            for run in [&mut slow, &mut fast] {
                run.game.reset_scene(Mode::Playing, stage, start);
            }
            for tenth in 0..19u32 {
                let bits = if tenth == 0 { BOOST } else { 0 };
                slow.advance(bits, true);
                fast.advance(bits, true);
                assert!(slow.game.boost_active() && fast.game.boost_active());
                assert_eq!(slow.game.stage_ticks, fast.game.stage_ticks, "stage {stage} from {start} at {tenth} tenths");
                // The same encounters, wherever a slot freed a tick apart put them.
                let live = |run: &Run| {
                    let mut live: Vec<Actor> = run.game.actors.iter().copied().filter(|a| a.kind != 0).collect();
                    live.sort_by_key(|a| (a.kind, a.origin_x, a.origin_y, a.age));
                    live
                };
                let (a, b) = (live(&slow), live(&fast));
                assert_eq!(a.len(), b.len(), "stage {stage} from {start} at {tenth} tenths: {a:?} / {b:?}");
                for (a, b) in a.iter().zip(&b) {
                    compared += 1;
                    assert_eq!((a.kind, a.age, a.origin_x, a.origin_y), (b.kind, b.age, b.origin_x, b.origin_y), "stage {stage} from {start} at {tenth} tenths");
                    assert!((a.pos.z - b.pos.z).abs() <= 1, "stage {stage} from {start} at {tenth} tenths: z {} and {}", a.pos.z, b.pos.z);
                }
            }
        }
    }
    assert!(compared > 300, "{compared} comparisons");
}

/// An explosion or a roll that starts between beats is drawn from its
/// start: the first frame shows no growth and no spin, and each later frame
/// at most one tick's worth more.
#[test]
fn effects_that_start_between_beats_start_from_nothing() {
    for offset in 0..12u32 {
        let mut run = Run::new(120, 0, false);
        for _ in 0..offset {
            run.step(0, true);
        }
        run.game.explosions = [Explosion::EMPTY; 6];
        run.game.explode(Vec3 { x: 0, y: 0, z: 900 }, 7);
        let size = |game: &Game| {
            let e = game.explosions[0];
            4 + (EXPLOSION_TICKS - e.ticks) as i16 * 3 + game.tween(3, game.tempo.explosion_born[0])
        };
        assert_eq!(size(&run.game), 4, "an explosion begun {offset} ticks in");

        run.game.flight = Flight::ZERO;
        run.game.roll_direction = 1;
        run.game.roll_ticks = ROLL_TICKS;
        run.game.roll_born = run.game.phase();
        let spin = |game: &Game| (game.ship_appearance(game.front()) as u8).wrapping_neg();
        assert_eq!(spin(&run.game), 0, "a roll begun {offset} ticks in");

        let (mut last_size, mut last_spin) = (4, 0u8);
        for _ in 0..24 {
            run.game.roll_cooldown = 255;
            run.step(0, true);
            if run.game.explosions[0].ticks > 0 {
                let now = size(&run.game);
                assert!((last_size..=last_size + 2).contains(&now), "{offset}: {last_size} then {now}");
                last_size = now;
            }
            if run.game.roll_ticks > 0 && run.game.flight.bank == 0 {
                let now = spin(&run.game);
                assert!(now >= last_spin && now - last_spin <= 5, "{offset}: spin {last_spin} then {now}");
                last_spin = now;
            }
        }
    }
}

/// The dust's clock and the title's drift move on every 120 Hz tick, the
/// dust twice as fast under boost.
#[test]
fn the_fine_clocks_move_every_tick() {
    let mut run = Run::new(120, 12, false);
    let time = |game: &Game| {
        let (beats, fine) = game.travel_time();
        beats as u32 * 12 + fine as u32
    };
    let mut before = time(&run.game);
    for tick in 0..600u32 {
        run.step(if tick == 100 { BOOST } else { 0 }, true);
        let moved = time(&run.game) - before;
        let expected = if run.game.boost_active() { 10 } else { 5 };
        assert_eq!(moved, expected, "the dust clock at tick {tick}");
        before = time(&run.game);
    }

    let mut run = Run::new(120, 0, false);
    run.game.reset_scene(Mode::Attract, 0, 0);
    let mut drift = Vec::new();
    for _ in 0..240 {
        run.step(0, false);
        drift.push(run.game.sky_parallax()[0]);
    }
    // At 50 Hz steps the drift moves a step every two beats, nearly five
    // 120 Hz ticks; blended, it never moves more than a unit a tick.
    assert!(drift.windows(2).all(|w| (w[1] - w[0]).abs() <= 1), "{drift:?}");
    let changes = drift.windows(2).filter(|w| w[1] != w[0]).count();
    assert!(changes > 50, "{changes} changes in 240 ticks: {drift:?}");
}

/// At 50 Hz every remainder is zero and the rate is the original whole beat.
#[test]
fn the_50_hz_game_has_no_remainders() {
    let mut run = Run::new(50, 12, true);
    for tick in 0..2000u32 {
        run.step(if tick % 400 == 10 { BOOST } else { 0 }, true);
        assert_eq!(run.game.rate(), Rate::WHOLE);
        assert_eq!((run.game.phase(), run.game.rail_fraction(), run.game.travel_time().1), (0, 0, 0));
    }
}
