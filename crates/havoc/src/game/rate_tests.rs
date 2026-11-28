//! Tick-length invariance: the simulation counts continuous beats, so the
//! same inputs at 50, 60, 120 and 144 Hz must play the same game. Runs are
//! compared every half second, where every one of these rates has completed
//! a whole number of ticks (25, 30, 60 and 72) and the same 25 beats.
use super::tests::{empty_segment, test_bank};
use super::*;
use std::println;
use std::vec::Vec;

const RATES: [u32; 4] = [50, 60, 120, 144];

/// One game at one rate.
struct Run {
    game: Game,
    hz: u32,
    tick: u32,
    authored: bool,
    /// The segment page of `segment.0`, built once per stage.
    segment: (u8, [u8; assets::SEGMENT_SIZE]),
    /// Sounds heard so far, by effect.
    heard: [u32; crate::audio::EFFECT_COUNT],
    /// Every actor that entered, in spawn order: kind and authored lane.
    spawned: Vec<(u8, f32, f32)>,
}

impl Run {
    fn new(hz: u32, stage: u8, authored: bool) -> Run {
        let mut game = Game::new();
        game.set_tick_hz(hz);
        game.reset_scene(Mode::Playing, stage, 0.0);
        let segment = (stage, Self::page(stage, authored));
        Run { game, hz, tick: 0, authored, segment, heard: [0; crate::audio::EFFECT_COUNT], spawned: Vec::new() }
    }

    fn page(stage: u8, authored: bool) -> [u8; assets::SEGMENT_SIZE] {
        if authored { enemies::authored::segment_bank(stage) } else { empty_segment(stage) }
    }

    /// Seconds since the run began.
    fn seconds(&self) -> f64 {
        f64::from(self.tick) / f64::from(self.hz)
    }

    /// Half a second with `bits` held; `shielded` keeps the ship from harm,
    /// so a hit landing a tick apart cannot send the runs down different
    /// paths.
    fn half(&mut self, bits: u8, shielded: bool) {
        for _ in 0..self.hz / 2 {
            self.step(bits, shielded);
        }
    }

    /// One tick.
    fn step(&mut self, bits: u8, shielded: bool) {
        self.tick += 1;
        if shielded {
            self.game.invulnerability = 200.0;
        }
        self.game.sample_input(InputSample { bits, pressed: 0, ms: (u64::from(self.tick) * 1000 / u64::from(self.hz)) as u16 });
        let stage = self.game.stage_id;
        if self.segment.0 != stage {
            self.segment = (stage, Self::page(stage, self.authored));
        }
        let before = self.game.actors;
        self.game.tick(&Segment::new(&self.segment.1).unwrap(), &test_bank(stage));
        // Slots fill lowest first in record order, and a slot freed this
        // tick is reused only on a later one.
        for (old, new) in before.iter().zip(&self.game.actors) {
            if new.kind != 0 && (old.kind == 0 || new.age < old.age) {
                self.spawned.push((new.kind, new.origin_x, new.origin_y));
            }
        }
        while let Some(event) = self.game.pop_audio() {
            self.heard[event.effect as usize] += 1;
        }
    }

    /// Rail units travelled since the start of stage 0, crossings included.
    fn rail(&self) -> f32 {
        f32::from(self.game.stage_id) * (SECTION_TICKS + TRANSITION_TICKS)
            + self.game.stage_ticks
            + self.game.transition_ticks
    }

    fn heard(&self, effect: Effect) -> u32 {
        self.heard[effect as usize]
    }

    /// The live actors, in a rate-independent order.
    fn live(&self) -> Vec<Actor> {
        let mut live: Vec<Actor> = self.game.actors.iter().copied().filter(|a| a.kind != 0).collect();
        live.sort_by(|a, b| {
            (a.kind, a.origin_x, a.origin_y, a.age)
                .partial_cmp(&(b.kind, b.origin_x, b.origin_y, b.age))
                .unwrap()
        });
        live
    }
}

fn runs(stage: u8, authored: bool) -> Vec<Run> {
    RATES.iter().map(|&hz| Run::new(hz, stage, authored)).collect()
}

/// `ticks` at `hz` last `seconds`, to within a tick.
fn assert_within_a_tick(ticks: u32, hz: u32, seconds: f64, what: &str) {
    let lasted = f64::from(ticks) / f64::from(hz);
    assert!(
        (lasted - seconds).abs() <= 1.0 / f64::from(hz) + 1e-9,
        "{what} at {hz} Hz: {lasted} s ({ticks} ticks), expected {seconds} s"
    );
}

#[test]
fn every_rate_counts_the_same_beats_each_half_second() {
    let mut runs = runs(0, false);
    for half in 1..=60u32 {
        for run in &mut runs {
            run.half(0, true);
            assert_eq!(run.game.tick_beats(), 50.0 / run.hz as f32);
            assert_eq!(run.game.tick_hz(), run.hz);
            crate::assert_near!(run.game.ticks, 25.0 * half as f32, 0.02, "the clock at {} Hz after {half} halves", run.hz);
        }
    }
    let ticks: Vec<u32> = runs.iter().map(|run| run.tick).collect();
    assert_eq!(ticks, [1500, 1800, 3600, 4320]);
}

/// A stage is still seventy-five seconds and a crossing eight, to the tick,
/// and the rail is at the same place at every matched time.
#[test]
fn stages_and_crossings_keep_their_length() {
    let mut runs = runs(0, false);
    let mut entered = [None; RATES.len()];
    let mut arrived = [None; RATES.len()];
    for _ in 0..168u32 {
        for (i, run) in runs.iter_mut().enumerate() {
            for _ in 0..run.hz / 2 {
                run.step(0, true);
                if entered[i].is_none() && run.game.mode == Mode::Transition {
                    entered[i] = Some(run.tick);
                }
                if arrived[i].is_none() && run.game.stage_id == 1 {
                    arrived[i] = Some(run.tick);
                }
            }
        }
        let reference = runs[0].rail();
        for run in &runs[1..] {
            // The rail may reach a section's end a tick apart, and the
            // crossing restarts from zero.
            crate::assert_near!(run.rail(), reference, 0.02 + run.game.tick_beats(),
                "the rail at {} Hz at {} s", run.hz, run.seconds());
        }
    }
    for (i, run) in runs.iter().enumerate() {
        let (start, end) = (entered[i].unwrap(), arrived[i].unwrap());
        assert_within_a_tick(start, run.hz, 75.0, "seventy-five seconds of stage");
        assert_within_a_tick(end - start, run.hz, 8.0, "eight seconds of crossing");
    }
}

/// The authored encounters spawn in the same order at the same rail
/// distances, fly the same paths and fire the same number of shots.
#[test]
fn enemies_keep_their_spawn_order_paths_and_fire() {
    let mut worst = [0.0f32; 4];
    for stage in [0u8, 2, 5, 9, 13] {
        let mut runs = runs(stage, true);
        let mut out_of_step = 0;
        let mut compared = 0;
        for half in 1..=80u32 {
            // Shots heard a tick before and at the matched time.
            let mut fired = [[0i64; 2]; RATES.len()];
            for (i, run) in runs.iter_mut().enumerate() {
                for _ in 1..run.hz / 2 {
                    run.step(0, true);
                }
                fired[i][0] = i64::from(run.heard(Effect::EnemyFire));
                run.step(0, true);
                fired[i][1] = i64::from(run.heard(Effect::EnemyFire));
            }
            let (reference, others) = runs.split_first().unwrap();
            for run in others {
                crate::assert_near!(run.game.stage_ticks, reference.game.stage_ticks, 0.05,
                    "stage {stage} at {} Hz after {half} halves", run.hz);
                let (a, b) = (reference.live(), run.live());
                // A spawn, a ram or a retirement on a matched instant may
                // fall a tick apart.
                if a.len() != b.len() {
                    out_of_step += 1;
                    continue;
                }
                for (a, b) in a.iter().zip(&b) {
                    compared += 1;
                    assert_eq!((a.kind, a.origin_x, a.origin_y), (b.kind, b.origin_x, b.origin_y),
                        "stage {stage} at {} Hz after {half} halves: the same encounters", run.hz);
                    for (axis, apart) in [a.pos.x - b.pos.x, a.pos.y - b.pos.y, a.pos.z - b.pos.z, a.age - b.age].into_iter().enumerate() {
                        worst[axis] = worst[axis].max(apart.abs());
                    }
                }
                // A gate may fall on the matched instant, where the
                // actors' ages (summed tick by tick) can place it either
                // side: each run's count lies within a tick of the other's.
                let i = RATES.iter().position(|&hz| hz == run.hz).unwrap();
                let (a, b) = (fired[0], fired[i]);
                assert!(b[0] <= a[1] && a[0] <= b[1],
                    "stage {stage} at {} Hz after {half} halves: {a:?} and {b:?} shots", run.hz);
            }
        }
        assert!(compared > 500, "stage {stage}: {compared} actor comparisons");
        assert!(out_of_step <= 8, "stage {stage}: {out_of_step} of 240 matched times out of step");
        assert!(runs[0].spawned.len() > 20, "stage {stage}: {} spawns", runs[0].spawned.len());
        for run in &runs[1..] {
            assert_eq!(run.spawned, runs[0].spawned, "stage {stage}: the spawn order at {} Hz", run.hz);
            assert_eq!(
                (run.game.spawn_cursor, run.game.repeat_spawn_cursor),
                (runs[0].game.spawn_cursor, runs[0].game.repeat_spawn_cursor),
                "stage {stage}: records consumed at {} Hz", run.hz
            );
            assert_eq!(run.heard(Effect::EnemyFire), runs[0].heard(Effect::EnemyFire),
                "stage {stage}: shots fired in forty seconds at {} Hz", run.hz);
        }
        assert!(runs[0].heard(Effect::EnemyFire) > 10);
    }
    println!("enemies differ by at most {worst:?} (x, y, z, age)");
    assert!(worst[..3].iter().all(|&apart| apart <= 0.5), "{worst:?}");
    assert!(worst[3] <= 0.05, "{worst:?}");
}

/// Holding fire through an authored stage destroys the same enemies for
/// the same score. The ship holds the start lane, which every rate's ship
/// keeps exactly: a moving ship's course differs by up to a unit between
/// rates, and enemies that steer for it (divers, rammers) follow.
#[test]
fn held_fire_scores_the_same_kills() {
    for stage in [2u8, 6, 13] {
        let mut runs = runs(stage, true);
        for _ in 0..80u32 {
            for run in &mut runs {
                run.half(FIRE, true);
            }
        }
        let (reference, others) = runs.split_first().unwrap();
        assert!(reference.game.kills > 0, "stage {stage}: nothing destroyed");
        for run in others {
            assert_eq!((run.game.kills, run.game.score), (reference.game.kills, reference.game.score),
                "stage {stage} at {} Hz", run.hz);
        }
    }
}

/// Held fire is ten shots a second, a boost two seconds of double speed and
/// four of cooldown, a roll half a second.
#[test]
fn weapons_boost_and_roll_keep_their_timing() {
    for hz in RATES {
        let mut run = Run::new(hz, 0, false);
        for _ in 0..10 {
            run.half(FIRE, true);
        }
        // The cooldown carries its overshoot: ten shots a second even where
        // a tenth of a second is not a whole number of ticks (144 Hz).
        assert_eq!(run.heard(Effect::Fire), 50, "five seconds of held fire at {hz} Hz");
    }

    let mut runs = runs(0, false);
    let mut active = [0u32; RATES.len()];
    for half in 0..16u32 {
        for (i, run) in runs.iter_mut().enumerate() {
            for tick in 0..run.hz / 2 {
                run.step(if half == 0 && tick == 0 { BOOST } else { 0 }, true);
                active[i] += run.game.boost_active() as u32;
            }
        }
        let (reference, others) = runs.split_first().unwrap();
        for run in others {
            crate::assert_near!(run.game.stage_ticks, reference.game.stage_ticks, 0.02,
                "the rail at {} Hz after {half} halves of a boost", run.hz);
            // The burst is set on its first tick after that tick's
            // countdown, so the cycle trails by one tick: `1 - dt` beats
            // against the 50 Hz game. Its length is checked below.
            let lag = if reference.game.boost_cycle > 0.0 { 1.0 - run.game.tick_beats() } else { 0.0 };
            crate::assert_near!(run.game.boost_cycle, reference.game.boost_cycle - lag, 0.02,
                "the boost cycle at {} Hz after {half} halves", run.hz);
        }
    }
    for (i, run) in runs.iter().enumerate() {
        assert_within_a_tick(active[i], run.hz, 2.0, "two seconds of afterburner");
        assert_eq!(run.game.boost_cycle, 0.0, "ready again after six seconds at {} Hz", run.hz);
    }

    // A double tap to the right: the roll spins for twenty-five beats.
    for hz in RATES {
        let mut run = Run::new(hz, 0, false);
        let mut rolling = 0;
        for tick in 1..=hz * 2 {
            let t = f64::from(tick) / f64::from(hz);
            let bits = if (0.1..0.2).contains(&t) || (0.3..0.4).contains(&t) { RIGHT } else { 0 };
            run.step(bits, true);
            rolling += (run.game.roll_ticks > 0.0) as u32;
        }
        assert_within_a_tick(rolling, hz, 0.5, "half a second of roll");
    }
}

/// Timers counted in beats end on the same beat at every rate: a downed
/// ship returns after seventy-five beats, a second and a half.
#[test]
fn the_respawn_wait_ends_on_the_same_beat() {
    for hz in RATES {
        let mut run = Run::new(hz, 0, false);
        run.half(0, true);
        run.game.invulnerability = 0.0;
        run.game.shield = 1;
        run.game.damage_player(10);
        assert_eq!(run.game.mode, Mode::Respawning);
        let downed = run.tick;
        while run.game.mode == Mode::Respawning {
            run.step(0, false);
        }
        assert_eq!(run.tick - downed, hz * 3 / 2, "seventy-five beats at {hz} Hz");
    }
}

/// The flight model has the same speeds, limits and time constants at every
/// rate: under the same stick the ships stay within a unit of each other
/// and come to rest on the same spots.
#[test]
fn the_ship_flies_the_same_course() {
    // Halves of a second.
    let script: [(u8, u32); 9] = [(RIGHT, 2), (0, 4), (LEFT | UP, 3), (0, 1), (RIGHT | DOWN, 8), (0, 4), (LEFT, 10), (UP, 6), (0, 4)];
    let mut runs = runs(0, false);
    let (mut worst, mut worst_speed) = (0.0f32, 0.0f32);
    for (bits, halves) in script {
        for _ in 0..halves {
            for run in &mut runs {
                run.half(bits, true);
            }
            let (reference, others) = runs.split_first().unwrap();
            for run in others {
                let (a, b) = (reference.game.player, run.game.player);
                worst = worst.max((a.x - b.x).abs()).max((a.y - b.y).abs());
                let (u, v) = (reference.game.flight.vel, run.game.flight.vel);
                worst_speed = worst_speed.max((u[0] - v[0]).abs()).max((u[1] - v[1]).abs());
            }
        }
        if bits == 0 && halves >= 4 {
            for run in &runs {
                assert_eq!(run.game.flight.vel, [0.0; 2], "settled at {} Hz", run.hz);
            }
        }
    }
    println!("the ships differ by at most {worst} units and {worst_speed} units a second");
    for run in &runs {
        assert_eq!((run.game.player.x, run.game.player.y), (-100.0, 65.0), "the {} Hz ship rests in the corner", run.hz);
    }
    assert!(worst <= 1.0, "{worst} units apart");
}

/// A fast ship answers the stick on the first tick.
#[test]
fn the_fast_ship_moves_on_the_first_tick() {
    for hz in [120, 144] {
        let mut run = Run::new(hz, 0, false);
        run.half(0, true);
        let before = run.game.flight;
        run.step(RIGHT, true);
        assert!(run.game.flight.vel[0] > before.vel[0], "velocity follows the stick one {hz} Hz tick later");
    }
}

/// A boss arrives at the same rail distance, closes at the same speed and
/// keeps its attack cadence.
#[test]
fn bosses_arrive_and_fire_on_time() {
    for stage in [3u8, 7, 11, 16] {
        let mut runs = runs(stage, true);
        for run in &mut runs {
            let start = run.game.boss_start_ticks();
            // Half a second before the arrival.
            run.game.reset_scene(Mode::Playing, stage, start - 25.0);
        }
        let mut started = [None; RATES.len()];
        for half in 1..=60u32 {
            for (i, run) in runs.iter_mut().enumerate() {
                for _ in 0..run.hz / 2 {
                    run.step(0, true);
                    if started[i].is_none() && run.game.boss_started {
                        started[i] = Some(run.tick);
                    }
                }
            }
            let (reference, others) = runs.split_first().unwrap();
            for run in others {
                crate::assert_vec_near!(run.game.bosses[0].pos, reference.game.bosses[0].pos, 0.1,
                    "stage {stage}: the boss at {} Hz after {half} halves", run.hz);
                let fired = |run: &Run| i64::from(run.heard(Effect::EnemyFire));
                assert!((fired(reference) - fired(run)).abs() <= 1, "stage {stage} at {} Hz after {half} halves", run.hz);
            }
        }
        for (i, run) in runs.iter().enumerate() {
            assert_within_a_tick(started[i].expect("the boss arrives"), run.hz, 0.5, "the boss's arrival");
            assert_eq!(run.game.bosses[0].pos.z, 680.0, "stage {stage}: the boss is parked at {} Hz", run.hz);
            assert_eq!(run.heard(Effect::EnemyFire), runs[0].heard(Effect::EnemyFire),
                "stage {stage}: shots in thirty seconds at {} Hz", run.hz);
        }
        assert!(runs[0].heard(Effect::EnemyFire) > 10);
    }
}

/// Holding fire on an exposed core destroys the boss for the same score
/// at about the same moment.
#[test]
fn a_boss_fight_ends_the_same_way() {
    let mut runs = runs(3, true);
    let mut defeated = [None; RATES.len()];
    for run in &mut runs {
        let start = run.game.boss_start_ticks();
        run.game.reset_scene(Mode::Playing, 3, start);
        run.game.bosses[0].left = 0;
        run.game.bosses[0].right = 0;
    }
    for _ in 0..60u32 {
        for (i, run) in runs.iter_mut().enumerate() {
            for _ in 0..run.hz / 2 {
                run.step(FIRE, true);
                if defeated[i].is_none() && run.game.boss_defeated {
                    defeated[i] = Some(run.seconds());
                }
            }
        }
    }
    let first = defeated[0].expect("the boss falls at 50 Hz");
    for (i, run) in runs.iter().enumerate() {
        let at = defeated[i].expect("the boss falls");
        assert_eq!(run.game.score, runs[0].game.score, "{} Hz", run.hz);
        // A shot lands on the first tick at or after its beat.
        let slack = 1.0 / f64::from(run.hz) + 1e-9;
        assert!((at - first).abs() <= slack, "{} Hz: defeated at {at} s, 50 Hz at {first} s", run.hz);
    }
}

/// The Gate Guardian's split takes a second at every rate and lands its
/// halves on the same spots.
#[test]
fn the_guardian_splits_in_a_second() {
    let mut runs = runs(17, false);
    for run in &mut runs {
        let start = run.game.boss_start_ticks();
        run.game.reset_scene(Mode::Playing, 17, start);
        for _ in 0..8 {
            run.half(0, true);
        }
        run.game.begin_boss_split();
        assert_eq!(run.game.boss_split_ticks, 50.0);
        for _ in 0..run.hz - 1 {
            run.step(0, true);
            assert!(run.game.boss_split_ticks > 0.0, "still splitting after under a second at {} Hz", run.hz);
        }
        run.step(0, true);
        assert_eq!(run.game.boss_split_ticks, 0.0, "one second at {} Hz", run.hz);
    }
    for run in &runs {
        for i in 0..2 {
            assert_eq!(run.game.bosses[i].pos, runs[0].game.bosses[i].pos, "child {i} at {} Hz", run.hz);
        }
    }
    assert_ne!(runs[0].game.bosses[0].pos.x, runs[0].game.bosses[1].pos.x);
}

/// The rail stands still through the Guardian's split, and so does the
/// scenery drawn from it.
#[test]
fn the_rail_and_its_scenery_stand_still_through_a_split() {
    for hz in RATES {
        let mut run = Run::new(hz, 17, false);
        let start = run.game.boss_start_ticks();
        run.game.reset_scene(Mode::Playing, 17, start);
        for _ in 0..7 {
            // Leave the rail between whole units.
            run.step(0, true);
        }
        run.game.begin_boss_split();
        let held = (run.game.stage_ticks, run.game.scenery_ticks());
        while run.game.boss_split_ticks != 0.0 {
            run.step(0, true);
            assert_eq!((run.game.stage_ticks, run.game.scenery_ticks()), held, "{hz} Hz");
        }
        run.step(0, true);
        assert!(run.game.stage_ticks > held.0, "and moves on after it at {hz} Hz");
    }
}

/// A boost that starts or ends between beats changes the rail's speed from
/// that tick: every tick moves it exactly one tick's travel, never a jump.
#[test]
fn a_boost_between_beats_neither_jumps_nor_overshoots() {
    for hz in [60, 120, 144] {
        let dt = 50.0 / hz as f32;
        for offset in 0..hz / 50 + 2 {
            let mut run = Run::new(hz, 0, false);
            for _ in 0..offset {
                run.step(0, true);
            }
            run.step(BOOST, true);
            let (mut before, mut boosted) = (run.game.stage_ticks, 1);
            for _ in 0..hz * 8 {
                run.step(0, true);
                let moved = run.game.stage_ticks - before;
                let expected = if run.game.boost_active() { 2.0 * dt } else { dt };
                crate::assert_near!(moved, expected, 1e-3, "boost pressed {offset} ticks in at {hz} Hz");
                boosted += run.game.boost_active() as u32;
                before = run.game.stage_ticks;
            }
            assert_within_a_tick(boosted, hz, 2.0, "two seconds of afterburner");
        }
    }
}

/// Under boost the rail crosses encounter distances between beats; the
/// encounters are as old and as far along as at 50 Hz.
#[test]
fn boosted_encounters_spawn_alike() {
    let mut compared = 0;
    for stage in [0u8, 5, 9] {
        for start in (0..3600u16).step_by(150) {
            let mut runs = runs(stage, true);
            for run in &mut runs {
                run.game.reset_scene(Mode::Playing, stage, f32::from(start));
                // Consume the records behind the start: only encounters the
                // boosted rail crosses from here are compared.
                let segment = Segment::new(&run.segment.1).unwrap();
                run.game.spawn_encounters(&segment, &test_bank(stage));
                run.game.actors = [Actor::EMPTY; ACTORS];
                run.game.pickups = [Pickup::EMPTY; 4];
                run.game.newborn = 0;
            }
            for half in 0..3u32 {
                for run in &mut runs {
                    for tick in 0..run.hz / 2 {
                        run.step(if half == 0 && tick == 0 { BOOST } else { 0 }, true);
                    }
                    assert!(run.game.boost_active());
                }
                let (reference, others) = runs.split_first().unwrap();
                for run in others {
                    crate::assert_near!(run.game.stage_ticks, reference.game.stage_ticks, 0.02,
                        "stage {stage} from {start} at {} Hz after {half} halves", run.hz);
                    let (a, b) = (reference.live(), run.live());
                    assert_eq!(a.len(), b.len(), "stage {stage} from {start} at {} Hz after {half} halves: {a:?} / {b:?}", run.hz);
                    for (a, b) in a.iter().zip(&b) {
                        compared += 1;
                        assert_eq!((a.kind, a.origin_x, a.origin_y), (b.kind, b.origin_x, b.origin_y),
                            "stage {stage} from {start} at {} Hz after {half} halves", run.hz);
                        crate::assert_near!(a.age, b.age, 0.01, "stage {stage} from {start} at {} Hz", run.hz);
                        crate::assert_near!(a.pos.z, b.pos.z, 0.5, "stage {stage} from {start} at {} Hz", run.hz);
                    }
                }
            }
        }
    }
    assert!(compared > 300, "{compared} comparisons");
}

/// An explosion or a roll that starts between beats is drawn from its
/// start: no growth and no spin at first, then exactly one tick's worth a
/// tick.
#[test]
fn effects_that_start_between_beats_start_from_nothing() {
    for hz in [60, 120, 144] {
        let dt = 50.0 / hz as f32;
        for offset in 0..hz / 50 + 2 {
            let mut run = Run::new(hz, 0, false);
            for _ in 0..offset {
                run.step(0, true);
            }
            run.game.explosions = [Explosion::EMPTY; 6];
            run.game.explode(Vec3::new(0.0, 0.0, 900.0), 7);
            let growth = |game: &Game| EXPLOSION_TICKS - game.explosions[0].ticks;
            assert_eq!(growth(&run.game), 0.0, "an explosion begun {offset} ticks in at {hz} Hz");

            run.game.flight = Flight::ZERO;
            run.game.roll_direction = 1;
            run.game.roll_ticks = ROLL_TICKS;
            let spin = |game: &Game| -game.ship_appearance(game.front()).0;
            assert_eq!(spin(&run.game), 0.0, "a roll begun {offset} ticks in at {hz} Hz");

            let (mut last_growth, mut last_spin) = (0.0, 0.0);
            for _ in 0..24 {
                run.game.roll_cooldown = 255.0;
                run.step(0, true);
                if run.game.explosions[0].ticks > 0.0 {
                    let now = growth(&run.game);
                    crate::assert_near!(now - last_growth, dt, 1e-3, "{offset}: growth {last_growth} then {now}");
                    last_growth = now;
                }
                if run.game.roll_ticks > 0.0 && run.game.flight.bank == 0.0 {
                    let now = spin(&run.game);
                    crate::assert_near!(now - last_spin, dt / ROLL_TICKS * crate::math::TURN, 1e-3,
                        "{offset}: spin {last_spin} then {now}");
                    last_spin = now;
                }
            }
        }
    }
}

/// The dust's clock and the title's drift move on every tick, the dust
/// twice as fast under boost.
#[test]
fn the_fine_clocks_move_every_tick() {
    for hz in [60, 120, 144] {
        let dt = 50.0 / hz as f32;
        let mut run = Run::new(hz, 12, false);
        let mut before = run.game.travel_time();
        for tick in 0..hz * 5 {
            run.step(if tick == 100 { BOOST } else { 0 }, true);
            let moved = run.game.travel_time() - before;
            let expected = if run.game.boost_active() { 2.0 * dt } else { dt };
            crate::assert_near!(moved, expected, 1e-3, "the dust clock at tick {tick} at {hz} Hz");
            before = run.game.travel_time();
        }

        let mut run = Run::new(hz, 0, false);
        run.game.reset_scene(Mode::Attract, 0, 0.0);
        let mut drift = Vec::new();
        for _ in 0..hz * 2 {
            run.step(0, false);
            drift.push(run.game.sky_parallax()[0]);
        }
        // The drift is continuous: every tick moves it a little.
        assert!(drift.windows(2).all(|w| (w[1] - w[0]).abs() <= dt), "{drift:?}");
        let changes = drift.windows(2).filter(|w| w[1] != w[0]).count();
        assert!(changes as u32 >= hz * 2 - 4, "{changes} changes in {} ticks at {hz} Hz", hz * 2);
    }
}

/// At 50 Hz every tick is one whole beat: the clocks and the rail stay on
/// whole numbers.
#[test]
fn the_50_hz_game_counts_whole_beats() {
    let mut run = Run::new(50, 12, true);
    for tick in 0..2000u32 {
        run.step(if tick % 400 == 10 { BOOST } else { 0 }, true);
        assert_eq!(run.game.tick_beats(), 1.0);
        for value in [run.game.ticks, run.game.stage_ticks, run.game.travel_time(), run.game.boost_cycle] {
            assert_eq!(value, value.round(), "tick {tick}");
        }
    }
}



/// The attract tour shows each scene for fifteen seconds, to the tick.
#[test]
fn the_attract_tour_hands_over_on_the_same_tick() {
    for hz in RATES {
        let mut run = Run::new(hz, 0, false);
        run.game.reset_scene(Mode::Attract, 0, 0.0);
        let mut ticks = 0;
        while run.game.stage_id == 0 {
            run.step(0, false);
            ticks += 1;
            assert!(ticks <= hz * 20, "no hand-over at {hz} Hz");
        }
        assert_eq!(run.game.mode, Mode::Attract);
        assert_eq!(ticks, 15 * hz, "the first scene's length at {hz} Hz");
    }
}

/// The animation clock wraps after a whole number of ticks, and everything
/// reading it modulo uses that period, so the dust clock and the hit flash
/// move one tick per tick across the wrap.
#[test]
fn the_clock_wraps_without_a_jump() {
    for hz in RATES {
        let dt = 50.0 / hz as f32;
        let mut run = Run::new(hz, 12, false);
        let period = run.game.clock_period();
        // Two ticks before the wrap, with boosted travel banked, so the dust
        // clock's sum is past both the period and 65536.
        run.game.ticks = period - 2.0 * dt;
        run.game.extra_travel_ticks = 1000.0;
        run.game.prepare_damage_feedback_frame();
        run.game.actor_hit_flash_ticks[0] = 9.0;
        let mut travel = run.game.travel_time();
        for tick in 0..4 {
            let flash = run.game.actor_hit_flash_ticks[0];
            run.step(0, true);
            run.game.prepare_damage_feedback_frame();
            crate::assert_near!(run.game.actor_hit_flash_ticks[0], flash - dt, 1e-2,
                "the hit flash at tick {tick} at {hz} Hz");
            let moved = (run.game.travel_time() - travel).rem_euclid(period);
            crate::assert_near!(moved, dt, 1e-2, "the dust clock at tick {tick} at {hz} Hz");
            travel = run.game.travel_time();
        }
        assert!(run.game.ticks < 4.0 * dt, "the clock wrapped at {hz} Hz: {}", run.game.ticks);
    }
}

/// A missile picks its target once a beat, on the tick that crosses one, at
/// every rate: the candidates it draws from, and so its random pick and the
/// generator's state, do not depend on the tick length. Here a fighter
/// passes the missile before the first beat ends.
#[test]
fn missiles_pick_the_same_targets() {
    let mut picks: Vec<Vec<(u8, u8)>> = Vec::new();
    for hz in RATES {
        let mut run = Run::new(hz, 12, false);
        let mut seen = Vec::new();
        for round in 0..6i16 {
            run.game.actors = [Actor::EMPTY; ACTORS];
            for (slot, x) in [-90, -30, 30, 90].into_iter().enumerate() {
                run.game.actors[slot + 1] = Actor {
                    pos: Vec3::new(f32::from(x + round * 7), 0.0, 2000.0),
                    origin_x: f32::from(x + round * 7),
                    kind: assets::FIGHTER,
                    hp: 3,
                    approach_speed: 8.0,
                    ..Actor::EMPTY
                };
            }
            // Five units ahead of the missile: passed before the first beat
            // ends, still ahead after a 120 Hz tick.
            // It comes first in id order, so it shifts every rank.
            run.game.actors[0] = Actor {
                pos: Vec3::new(150.0, 60.0, 205.0),
                origin_x: 150.0,
                origin_y: 60.0,
                kind: assets::FIGHTER,
                hp: 3,
                approach_speed: 8.0,
                ..Actor::EMPTY
            };
            run.game.shots[0] = Shot { pos: Vec3::new(0.0, 0.0, 200.0), kind: 3, damage: 4, ..Shot::EMPTY };
            run.game.set_missile_lock(0, 0);
            run.half(0, true);
            assert_eq!(run.game.shots[0].kind, 3, "round {round} at {hz} Hz: the missile is still flying");
            seen.push((run.game.missile_lock(0), run.game.missile_rng));
        }
        picks.push(seen);
    }
    assert!(picks[0].iter().all(|&(lock, _)| (2..=5).contains(&lock)), "{:?}", picks[0]);
    for (hz, seen) in RATES.iter().zip(&picks) {
        assert_eq!(seen, &picks[0], "picks at {hz} Hz");
    }
}
