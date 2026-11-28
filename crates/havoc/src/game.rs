//! Deterministic rail-shooter simulation. Input is sampled independently at
//! display refresh rate, so every display uses the same millisecond gesture
//! windows.
//!
//! Time is continuous and counted in the C64 game's 20 ms *beats*: every
//! authored quantity is a speed per beat or a duration in beats, so the
//! numbers read as they were made. A tick lasts `dt` beats (1 at 50 Hz, 5/12
//! at 120 Hz; `set_tick_hz`). Motion moves by its speed times `dt`; timers
//! count down by `dt`; events authored on whole beats (fire gates, cadences)
//! happen when their beat is crossed, once each at any tick length.
use crate::assets::{self, AssetBank, Segment, Spawn, StageInfo};
use crate::audio::{AudioEvent, Effect, MusicState};
use crate::{emit_mesh, GeometrySink, Vec3, TERRAIN_CLEAR_GEOMETRY};

mod boss;
mod boss_render;
use boss::{BossInstance, INITIAL_BOSSES};

pub const UP: u8 = 1;
pub const DOWN: u8 = 2;
pub const LEFT: u8 = 4;
pub const RIGHT: u8 = 8;
pub const FIRE: u8 = 16;
pub const BOOST: u8 = 32;
pub const INPUT_MASK: u8 = UP | DOWN | LEFT | RIGHT | FIRE | BOOST;
/// Beats the afterburner burns for, and cools for afterwards.
pub const BOOST_TICKS: f32 = 100.0;
pub const BOOST_COOLDOWN_TICKS: f32 = 200.0;
pub const MISSION_DISTANCE: u32 = assets::SEGMENT_DISTANCE * assets::SEGMENT_COUNT as u32;
/// Scenic crossing length in rail units (eight seconds at cruise speed).
pub const TRANSITION_TICKS: f32 = 400.0;
/// Fixed camera-space backdrop geometry; nearer scene geometry still occludes it.
pub const STATIC_SKY: u8 = 2;
const PLAYER_Z: f32 = 180.0;
/// Beats a barrel roll spins for.
const ROLL_TICKS: f32 = 25.0;
/// Beats an explosion grows for.
const EXPLOSION_TICKS: f32 = 18.0;
/// World units the rail advances a beat (eight per rail unit).
const SPEED: f32 = 8.0;
/// The second player's ship joins and returns to the right of the first's lane.
const SECOND_SHIP_X: f32 = 48.0;
/// A three-quarter-size hostile projectile.
const ENEMY_SHOT_RADIUS: f32 = 4.0;
/// Actors fly past the camera instead of vanishing: they stay alive and drawn
/// until the deepest actor mesh (72 units, checked by the asset tests) is
/// entirely behind the near plane, where the renderer rejects every face.
pub const ACTOR_RETIRE_Z: f32 = crate::render::NEAR - 72.0;
const ENEMY_RAM_DEPTH: f32 = assets::enemy_scaled(32) as f32;
const BOSS_TURRET_X: f32 = (65 * assets::BOSS_SCALE) as f32;
const BOSS_TURRET_Y: f32 = (15 * assets::BOSS_SCALE) as f32;
const BOSS_TURRET_Z: f32 = (-35 * assets::BOSS_SCALE) as f32;
const BOSS_CORE_Z: f32 = (-100 * assets::BOSS_SCALE) as f32;
const BOSS_TURRET_RADIUS: f32 = (23 * assets::BOSS_SCALE) as f32;
const BOSS_CORE_RADIUS: f32 = (30 * assets::BOSS_SCALE) as f32;
const BOSS_HIT_DEPTH: f32 = (48 * assets::BOSS_SCALE) as f32;
const PICKUP_MAGNET_RANGE: f32 = 64.0;
const PICKUP_MAGNET_DEPTH: f32 = 240.0;
const PICKUP_MAGNET_SPEED: f32 = 2.0;
const BOSS_SIDE_HP: u8 = 40;
const BOSS_CORE_HP: u8 = 120;
/// Rail units in a section.
pub const SECTION_TICKS: f32 = 3750.0;
pub const MISSION_TICKS: u32 = 3750 * assets::SEGMENT_COUNT as u32;
/// Points per stored score unit: every award is a multiple of it.
pub const SCORE_UNIT: u32 = 25;
const _: () = assert!(25 % SCORE_UNIT == 0 && 50 % SCORE_UNIT == 0 && 5000 % SCORE_UNIT == 0);
/// Score units for an award in points; tests state awards in points.
#[cfg(test)]
pub(crate) const fn units(points: u32) -> u16 {
    (points / SCORE_UNIT) as u16
}
const BOSS_START_TICKS: f32 = 1000.0;
const SPACE_BOSS_START_TICKS: f32 = 2500.0;
const ATTRACT_TICKS: f32 = 750.0;
const ACTORS: usize = 12;
/// Repeat ordinary encounters after 3.375 seconds without enlarging the cache.
const ENEMY_REPEAT_DISTANCE: u16 = 1350;
/// Beats of white and then of recovery after an enemy takes damage.
const ENEMY_HIT_FLASH_TICKS: f32 = 10.0;
/// An enemy hit awaiting its first rendered frame.
const ENEMY_HIT_FLASH_PENDING: f32 = ENEMY_HIT_FLASH_TICKS * 2.0 + 1.0;
const SHOTS: usize = 24;
const MISSILE_SEED: u8 = 0xa5;
const AUDIO_CAPACITY: usize = 8;
const DOUBLE_TAP_WINDOW_MS: u16 = 500;
/// Fire released this long charges a homing missile; the remembered release
/// instant is held within this window of the present.
const CHARGE_FULL_MS: u16 = 2000;
const FIRE_ARMED: u8 = 1;
const LEFT_ARMED: u8 = 2;
const RIGHT_ARMED: u8 = 4;
const SHOT_PENDING: u8 = 8;
const BOMB_PENDING: u8 = 16;
const START_PENDING: u8 = 32;
const BOOST_PENDING: u8 = 64;
const BOOST_ACTIVE: u8 = 128;
/// The animation clock wraps after this many beats (as the C64's 16-bit
/// counter did), which keeps its fractional precision fine.
const CLOCK_PERIOD: f32 = 65536.0;
/// One beat in seconds.
pub const BEAT_SECONDS: f32 = 0.02;

/// `clock + step`, where both are whole numbers of ticks of `grid` beats (the
/// exact `50 / hz`): the sum lands exactly on that grid, so a clock advanced by
/// thousands of ticks never drifts (f32 sums of 5/12 would) and whole-beat
/// thresholds are met on the tick the arithmetic says. A clock off the grid
/// (set by hand) just adds.
#[inline(always)]
fn advance_clock(clock: f32, step: f32, grid: f64) -> f32 {
    let sum = clock + step;
    let ticks = (f64::from(sum) / grid).round();
    let on_grid = (ticks * grid) as f32;
    if f64::from((sum - on_grid).abs()) <= 1e-2 * grid { on_grid } else { sum }
}

/// The animation clock's actual period at a tick of `grid` beats: the whole
/// number of ticks closest below `CLOCK_PERIOD` (all of it at 50 Hz, 65535.83
/// beats at 120 Hz). Everything that takes the clock modulo uses this.
#[inline(always)]
fn clock_period(grid: f64) -> f32 {
    ((f64::from(CLOCK_PERIOD) / grid).floor() * grid) as f32
}

/// Wrap the animation clock after `clock_period`, so it stays on its tick
/// grid.
#[inline(always)]
fn wrap_clock(clock: f32, grid: f64) -> f32 {
    let period = clock_period(grid);
    if clock >= period { advance_clock(clock, -period, grid) } else { clock }
}

/// The whole beats `n` crossed by a clock moving from `prev` to `now`:
/// `prev < n <= now`. One each at 50 Hz, one on some ticks at 120 Hz.
#[inline(always)]
fn beats_crossed(prev: f32, now: f32) -> core::ops::RangeInclusive<i32> {
    // A clock landing within a thousandth of a beat of a whole beat has
    // reached it (f32 sums of 5/12 drift by far less).
    let first = (prev + 1e-3).floor() as i32 + 1;
    let last = (now + 1e-3).floor() as i32;
    first..=last
}


// Per-level switches compile into three bytes. Shadow ink is selected separately
// by shadow_color so the Space Carrier can contrast with its gray deck.
static SHADOW_LEVELS: [u8; 3] = {
    #[rustfmt::skip]
    const LEVELS: [bool; assets::SEGMENT_COUNT as usize] = [
        true,  // Lowland Approach
        true,  // Crystal Cave
        true,  // Iron Canyon
        true,  // Canyon Gate
        true,  // Ashen Wastes
        true,  // Foundry Belt
        true,  // Fortress Run
        true,  // Citadel Core
        true,  // Storm Front
        true,  // Meteor Reach
        true,  // Carrier Coast
        true,  // Carrier Assault
        false, // Asteroid Belt
        false, // Shattered Moon
        false, // Ship Graveyard
        false, // Orbital Shipyard
        true,  // Space Carrier
        false, // Jump Gate
    ];
    let mut packed = [0; 3];
    let mut stage = 0;
    while stage < LEVELS.len() {
        if LEVELS[stage] {
            packed[stage / 8] |= 1 << (stage & 7);
        }
        stage += 1;
    }
    packed
};

mod enemies;
pub mod flight;
mod math;
use flight::Flight;
use math::swept_z;

#[derive(Clone, Copy, Default, Debug)]
#[cfg_attr(test, derive(PartialEq, Eq))]
pub struct InputSample {
    pub bits: u8,
    /// Rising edges accumulated since the previous sample, if any.
    pub pressed: u8,
    /// A 16-bit millisecond clock, wrapping every 65.5 s: every instant the
    /// simulation remembers is kept within two seconds of the present.
    pub ms: u16,
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Title,
    Playing,
    Respawning,
    Victory,
    GameOver,
    Attract,
    Transition,
}

/// Latest effect request since presentation last sampled the simulation.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentationEvent {
    None,
    Bomb,
    Reset,
    /// The player took damage: a short shake with a red border flash.
    /// A pending bomb outranks it; a reset replaces either.
    Hit,
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuMusicStatus {
    Title,
    Soundtrack,
    Victory,
}

static MENU_TRACK_NEIGHBORS: [[crate::digital::Track; crate::digital::Track::ALL.len()]; 2] =
    crate::digital::SOUNDTRACK_NEIGHBORS;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hud {
    pub mode: Mode,
    pub story_mode: bool,
    pub menu_music: MenuMusicStatus,
    pub shield: u8,
    pub bombs: u8,
    pub lives: u8,
    pub charge: u8,
    /// Boost gauge: full when ready, draining while active, refilling on cooldown.
    pub boost: u8,
    pub boost_active: bool,
    /// In units of `SCORE_UNIT` points; the HUD prints `score * SCORE_UNIT`.
    pub score: u16,
    /// Distance into the current section, 0..=30,000 world units.
    pub distance: u16,
    pub section: u8,
    pub roll_ticks: f32,
    /// Combined remaining boss health, normalized to 0..100.
    pub boss_shield: u8,
    pub boss_kind: u8,
    /// Elapsed victory-reveal beats, capped at the settled results screen.
    pub victory_ticks: f32,
}

#[derive(Clone, Copy)]
#[cfg_attr(test, derive(Debug, PartialEq))]
pub(crate) struct Actor {
    pos: Vec3,
    origin_x: f32,
    origin_y: f32,
    /// Beats since the actor entered.
    age: f32,
    kind: u8,
    hp: u8,
    flags: u8,
    /// Its closing speed, world units a beat (missile guidance leads by it).
    approach_speed: f32,
}
impl Actor {
    #[inline(always)]
    fn small_debris(&self) -> bool {
        // Checked encounter pages permit this bit only on orbital ROCKs.
        self.flags & assets::SMALL_DEBRIS != 0
    }
    const EMPTY: Self = Self {
        pos: Vec3::ZERO,
        origin_x: 0.0,
        origin_y: 0.0,
        age: 0.0,
        kind: 0,
        hp: 0,
        flags: 0,
        approach_speed: 0.0,
    };
}
#[derive(Clone, Copy)]
#[cfg_attr(test, derive(Debug, PartialEq))]
struct Shot {
    pos: Vec3,
    /// Sideways and vertical velocity, world units a beat.
    dx: f32,
    dy: f32,
    damage: u8,
    kind: u8,
}
impl Shot {
    const EMPTY: Self = Self {
        pos: Vec3::ZERO,
        dx: 0.0,
        dy: 0.0,
        damage: 0,
        kind: 0,
    };
}
#[derive(Clone, Copy)]
#[cfg_attr(test, derive(Debug, PartialEq))]
struct Pickup {
    pos: Vec3,
    kind: u8,
}
impl Pickup {
    const EMPTY: Self = Self {
        pos: Vec3::ZERO,
        kind: 0,
    };
}
#[derive(Clone, Copy)]
#[cfg_attr(test, derive(Debug, PartialEq))]
struct Explosion {
    pos: Vec3,
    /// Beats left to grow.
    ticks: f32,
    color: u8,
}
impl Explosion {
    const EMPTY: Self = Self {
        pos: Vec3::ZERO,
        ticks: 0.0,
        color: 0,
    };
}

#[derive(Clone, Copy)]
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
struct Controls {
    bits: u8,
    // Sixteen-bit milliseconds: the windows below are all under two seconds
    // and `sample` keeps every remembered instant within its window.
    now: u16,
    released_at: u16,
    fire_at: u16,
    left_at: u16,
    right_at: u16,
    flags: u8,
    cached_charge: u8,
    shot_charge: u8,
    roll_pending: i8,
}
impl Controls {
    const NEW: Self = Self {
        bits: 0,
        now: 0,
        released_at: 0,
        fire_at: 0,
        left_at: 0,
        right_at: 0,
        flags: 0,
        cached_charge: 0,
        shot_charge: 0,
        roll_pending: 0,
    };
    // The HUD reads charge outside SIM. Sampling performs the timer arithmetic
    // in SIM and leaves this byte available in every phase.
    #[inline(always)]
    fn charge(&self) -> u8 {
        self.cached_charge
    }
    #[inline(never)]
    fn computed_charge(&self) -> u8 {
        if self.bits & FIRE != 0 {
            return 0;
        }
        let elapsed = self.now.wrapping_sub(self.released_at);
        if elapsed <= 1000 {
            0
        } else if elapsed >= CHARGE_FULL_MS {
            255
        } else {
            ((elapsed - 1000) * 51 / 200) as u8
        }
    }
    #[inline(never)]
    fn sample(&mut self, input: InputSample) {
        let old = self.bits;
        let pressed = input.pressed | (input.bits & !old);
        if pressed & BOOST != 0 {
            self.flags |= BOOST_PENDING;
        }
        self.now = input.ms;
        if old & FIRE != 0 && input.bits & FIRE == 0 {
            self.released_at = input.ms;
        }
        // The clock wraps every 65.5 s. Samples arrive every frame (also
        // while paused), so holding each remembered instant within its window
        // keeps a stale one from ever looking recent again: a saturated
        // charge stays saturated and an expired tap is disarmed.
        if input.ms.wrapping_sub(self.released_at) > CHARGE_FULL_MS {
            self.released_at = input.ms.wrapping_sub(CHARGE_FULL_MS);
        }
        if input.ms.wrapping_sub(self.fire_at) > DOUBLE_TAP_WINDOW_MS {
            self.flags &= !FIRE_ARMED;
        }
        if input.ms.wrapping_sub(self.left_at) > DOUBLE_TAP_WINDOW_MS {
            self.flags &= !LEFT_ARMED;
        }
        if input.ms.wrapping_sub(self.right_at) > DOUBLE_TAP_WINDOW_MS {
            self.flags &= !RIGHT_ARMED;
        }
        // Charge is measured before storing the newly held fire button.
        if pressed & FIRE != 0 {
            self.shot_charge = self.computed_charge();
            self.flags |= SHOT_PENDING;
            self.flags |= START_PENDING;
            if self.flags & FIRE_ARMED != 0 {
                self.flags |= BOMB_PENDING;
                self.flags &= !FIRE_ARMED;
            } else {
                self.fire_at = input.ms;
                self.flags |= FIRE_ARMED;
            }
        }
        if input.bits & (LEFT | RIGHT) == LEFT | RIGHT {
            self.flags &= !LEFT_ARMED;
            self.flags &= !RIGHT_ARMED;
        } else {
            if pressed & LEFT != 0 {
                if self.flags & LEFT_ARMED != 0 {
                    self.roll_pending = -1;
                    self.flags &= !LEFT_ARMED;
                } else {
                    self.left_at = input.ms;
                    self.flags |= LEFT_ARMED;
                }
            }
            if pressed & RIGHT != 0 {
                if self.flags & RIGHT_ARMED != 0 {
                    self.roll_pending = 1;
                    self.flags &= !RIGHT_ARMED;
                } else {
                    self.right_at = input.ms;
                    self.flags |= RIGHT_ARMED;
                }
            }
        }
        self.bits = input.bits;
        self.cached_charge = self.computed_charge();
    }
    #[inline(never)]
    fn clear_pending(&mut self) {
        self.flags &= FIRE_ARMED | LEFT_ARMED | RIGHT_ARMED | BOOST_ACTIVE;
        self.roll_pending = 0;
    }
}

/// One player's ship. The first player's ship opens `Game` field by field in
/// exactly this order; the second player's waits in `Game::reserve`.
/// `Game::swap_seats` exchanges the two, so every ship routine (controls,
/// flight, weapons, damage, scoring) serves either player unchanged.
///
/// The timers count beats.
#[repr(C)]
#[derive(Clone, Copy)]
#[cfg_attr(test, derive(Debug, PartialEq))]
pub(crate) struct Ship {
    controls: Controls,
    player: Vec3,
    flight: Flight,
    score: u16,
    kills: u16,
    boost_cycle: f32,
    shot_cooldown: f32,
    invulnerability: f32,
    hit_flash_ticks: f32,
    roll_ticks: f32,
    roll_cooldown: f32,
    respawn_ticks: f32,
    shield: u8,
    bombs: u8,
    bomb_kills: u8,
    lives: u8,
    roll_direction: i8,
}
impl Ship {
    const EMPTY: Self = Self {
        controls: Controls::NEW,
        player: Vec3::ZERO,
        flight: Flight::ZERO,
        score: 0,
        kills: 0,
        boost_cycle: 0.0,
        shot_cooldown: 0.0,
        invulnerability: 0.0,
        hit_flash_ticks: 0.0,
        roll_ticks: 0.0,
        roll_cooldown: 0.0,
        respawn_ticks: 0.0,
        shield: 0,
        bombs: 0,
        bomb_kills: 0,
        lives: 0,
        roll_direction: 0,
    };
}

/// Input devices, numbered from one in `Game::devices`: the low nibble is
/// the first player's device, the high nibble the second's (zero: none).
pub const DEVICE_JOY2: u8 = 0;
pub const DEVICE_JOY1: u8 = 1;
pub const DEVICE_KEYBOARD: u8 = 2;

/// One controller sample of every device: port 2, port 1 and the keyboard.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct DeviceSample {
    pub bits: [u8; 3],
    pub pressed: [u8; 3],
    pub ms: u16,
}

/// All simulation state is resident; no heap, filesystem, or REU access occurs
/// here. Asset records and meshes are supplied by the platform's prefetched views.
#[cfg_attr(test, derive(Debug, PartialEq))]
#[repr(C)]
pub struct Game {
    // The first player's ship: these fields stay first, matching `Ship`.
    controls: Controls,
    player: Vec3,
    /// Fractional position, velocity and attitude of the ship (flight.rs).
    flight: Flight,
    /// Every award is a multiple of 25 points, so the score is counted in
    /// 25-point units: 16-bit arithmetic still reaches past the 999,999 display.
    score: u16,
    kills: u16,
    // 300..200 active, 200..0 cooling, 0 ready, in beats.
    boost_cycle: f32,
    shot_cooldown: f32,
    invulnerability: f32,
    hit_flash_ticks: f32,
    roll_ticks: f32,
    roll_cooldown: f32,
    // Respawning mode's delay; in co-op, also a downed ship's return delay.
    respawn_ticks: f32,
    shield: u8,
    bombs: u8,
    // Low nibble: kills toward a bomb; high nibble: pickup opportunities (0..2).
    bomb_kills: u8,
    lives: u8,
    roll_direction: i8,
    // Kept beside the leading ship so co-op code addresses both with
    // short offsets.
    /// The second player's ship while the first player's occupies the
    /// leading fields (and the first's while `swapped`).
    reserve: Ship,
    /// Device numbers (one-based) of the first (low nibble) and second
    /// (high nibble) player; zero when a seat is empty.
    devices: u8,
    /// True while `swap_seats` has the second player's ship in front.
    swapped: bool,
    /// Co-op camera target: the flying ships' mean x and y.
    view: [f32; 2],
    /// Arguments of the closure passed to `each_ship`.
    hit_amount: u8,
    hit_dodge: bool,
    hit_at: Vec3,
    /// The bank `update_ships` hands to each ship's controls (an address).
    ship_bank: usize,
    /// The point enemy fire aims at; on the target it alternates between
    /// the flying ships each tick (updated with the ships).
    aim: [f32; 2],
    aim_turn: u8,
    /// Lives for a new or rejoining ship: 99 in Story mode, else 3.
    start_lives: u8,
    /// Each seat's sample, staged natively by coop_route.
    staged: [InputSample; 2],
    mode: Mode,
    presentation_event: PresentationEvent,
    /// The rail's position in the section, in rail units of eight world
    /// units; a boost advances two a beat.
    stage_ticks: f32,
    stage_id: u8,
    stage_info: StageInfo,
    /// Rail units travelled through a scenic crossing.
    transition_ticks: f32,
    /// The animation clock, in beats (wrapping at `CLOCK_PERIOD`).
    ticks: f32,
    /// Beats in the current menu, attract tour or result screen.
    menu_ticks: f32,
    menu_activity: bool,
    /// Menu track selection survives scene resets; victory selects Galactic.
    menu_music_track: u8,
    /// Playlist preference survives scene resets and new runs.
    menu_soundtrack: bool,
    /// Title selection persists until the program restarts.
    story_mode: bool,
    audio_head: u8,
    audio_len: u8,
    spawn_cursor: u8,
    repeat_spawn_cursor: u8,
    encounter_seed: u8,
    spawn_segment: u8,
    bosses: [BossInstance; 4],
    boss_phase: u8,
    /// Beats left of a splitting wave's flight.
    boss_split_ticks: f32,
    boss_started: bool,
    boss_defeated: bool,
    actors: [Actor; ACTORS],
    shots: [Shot; SHOTS],
    pickups: [Pickup; 4],
    explosions: [Explosion; 6],
    audio: [AudioEvent; AUDIO_CAPACITY],
    // One lock per shot: 0 none, 1..12 actors, 13..24 boss parts. Bit 7
    // marks a projectile fired by the second player.
    missile_targets: [u8; SHOTS],
    missile_rng: u8,
    // Beats of hit feedback: 0 ready, up to 10 recovering, up to 20 white,
    // 21 awaiting its first frame.
    actor_hit_flash_ticks: [f32; ACTORS],
    damage_feedback_tick: f32,
    // Adds only boosted travel to the continuous dust clock, never combat time.
    extra_travel_ticks: f32,
    /// Beats one tick lasts: 1 at 50 Hz.
    dt: f32,
    /// Ticks a second, of which `dt` is 50 / hz beats.
    hz: u32,
    /// The actor slots filled this tick: they start where they belong at the
    /// tick's end, so this tick's update leaves them alone.
    newborn: u16,
}

// The leading ship fields must match `Ship` byte for byte.
const _: () = {
    use core::mem::offset_of;
    assert!(offset_of!(Game, controls) == offset_of!(Ship, controls));
    assert!(offset_of!(Game, player) == offset_of!(Ship, player));
    assert!(offset_of!(Game, flight) == offset_of!(Ship, flight));
    assert!(offset_of!(Game, score) == offset_of!(Ship, score));
    assert!(offset_of!(Game, kills) == offset_of!(Ship, kills));
    assert!(offset_of!(Game, boost_cycle) == offset_of!(Ship, boost_cycle));
    assert!(offset_of!(Game, shot_cooldown) == offset_of!(Ship, shot_cooldown));
    assert!(offset_of!(Game, invulnerability) == offset_of!(Ship, invulnerability));
    assert!(offset_of!(Game, hit_flash_ticks) == offset_of!(Ship, hit_flash_ticks));
    assert!(offset_of!(Game, roll_ticks) == offset_of!(Ship, roll_ticks));
    assert!(offset_of!(Game, roll_cooldown) == offset_of!(Ship, roll_cooldown));
    assert!(offset_of!(Game, respawn_ticks) == offset_of!(Ship, respawn_ticks));
    assert!(offset_of!(Game, shield) == offset_of!(Ship, shield));
    assert!(offset_of!(Game, bombs) == offset_of!(Ship, bombs));
    assert!(offset_of!(Game, bomb_kills) == offset_of!(Ship, bomb_kills));
    assert!(offset_of!(Game, lives) == offset_of!(Ship, lives));
    assert!(offset_of!(Game, roll_direction) == offset_of!(Ship, roll_direction));
    assert!(offset_of!(Game, reserve) >= core::mem::size_of::<Ship>());
};

impl Default for Game {
    fn default() -> Self {
        Self::new()
    }
}
impl Game {
    pub const fn new() -> Self {
        Self {
            controls: Controls::NEW,
            mode: Mode::Title,
            presentation_event: PresentationEvent::None,
            player: Vec3::new(0.0, 0.0, PLAYER_Z),
            flight: Flight::ZERO,
            stage_ticks: 0.0,
            stage_id: 0,
            stage_info: StageInfo::FIRST,
            transition_ticks: 0.0,
            score: 0,
            ticks: 0.0,
            menu_ticks: 0.0,
            menu_activity: false,
            menu_music_track: crate::digital::Track::HammondRocker as u8,
            menu_soundtrack: false,
            story_mode: false,
            actors: [Actor::EMPTY; ACTORS],
            shots: [Shot::EMPTY; SHOTS],
            missile_targets: [0; SHOTS],
            missile_rng: MISSILE_SEED,
            actor_hit_flash_ticks: [0.0; ACTORS],
            damage_feedback_tick: 0.0,
            boost_cycle: 0.0,
            extra_travel_ticks: 0.0,
            dt: 1.0,
            hz: 50,
            newborn: 0,
            pickups: [Pickup::EMPTY; 4],
            explosions: [Explosion::EMPTY; 6],
            audio: [AudioEvent {
                effect: Effect::Fire,
                pan: 0,
            }; AUDIO_CAPACITY],
            audio_head: 0,
            audio_len: 0,
            spawn_cursor: 0,
            repeat_spawn_cursor: 0,
            encounter_seed: 0,
            spawn_segment: 0,
            shield: 100,
            bombs: 3,
            bomb_kills: 0,
            lives: 3,
            shot_cooldown: 0.0,
            invulnerability: 0.0,
            hit_flash_ticks: 0.0,
            roll_ticks: 0.0,
            roll_cooldown: 0.0,
            roll_direction: 0,
            respawn_ticks: 0.0,
            bosses: INITIAL_BOSSES,
            boss_phase: 0,
            boss_split_ticks: 0.0,
            boss_started: false,
            boss_defeated: false,
            kills: 0,
            reserve: Ship::EMPTY,
            devices: 0,
            swapped: false,
            view: [0.0; 2],
            hit_amount: 0,
            hit_dodge: false,
            hit_at: Vec3::ZERO,
            ship_bank: 0,
            aim: [0.0; 2],
            aim_turn: 0,
            start_lives: 3,
            staged: [InputSample { bits: 0, pressed: 0, ms: 0 }; 2],
        }
    }
    #[inline(never)]
    pub fn sample_input(&mut self, input: InputSample) {
        if matches!(self.mode, Mode::Title | Mode::Attract)
            && (input.bits | input.pressed) & INPUT_MASK != 0
        {
            // Keep short pulses until the next simulation tick, even if the
            // controller is released again between display-rate samples.
            self.menu_activity = true;
        }
        let before = self.controls.charge();
        self.controls.sample(input);
        // A press during cooldown must not wait in the input queue until ready.
        if self.boost_cycle > 0.0 || !matches!(self.mode, Mode::Playing | Mode::Transition) {
            self.controls.flags &= !BOOST_PENDING;
        }
        if before < 255 && self.controls.charge() == 255
            && matches!(self.mode, Mode::Playing | Mode::Transition) {
            self.sound(Effect::MissileReady, 0);
        }
    }
    pub fn sample_devices(&mut self, sample: &DeviceSample) {
        let ms = sample.ms;
        let first = self.devices & 15;
        let flying = matches!(self.mode, Mode::Playing | Mode::Transition | Mode::Respawning);
        if !flying || first == 0 {
            let mut bits = 0;
            let mut pressed = 0;
            for device in (0..3).rev() {
                bits |= sample.bits[device];
                pressed |= sample.pressed[device];
                if !flying && sample.pressed[device] & FIRE != 0 {
                    self.devices = device as u8 + 1;
                }
            }
            self.sample_input(InputSample { bits, pressed, ms });
            return;
        }
        let joinable = matches!(self.mode, Mode::Playing | Mode::Transition);
        let one = (first - 1) as usize;
        let keys = DEVICE_KEYBOARD + 1;
        let shift = if first == keys || self.devices >> 4 == keys { 0 } else { BOOST };
        self.sample_input(InputSample {
            bits: sample.bits[one] | sample.bits[DEVICE_KEYBOARD as usize] & shift,
            pressed: sample.pressed[one] | sample.pressed[DEVICE_KEYBOARD as usize] & shift,
            ms,
        });
        if joinable && self.lives == 0 && sample.pressed[one] & FIRE != 0 {
            // A retired first player returns while the second still flies.
            self.join_ship();
        }
        let second = self.devices >> 4;
        if second != 0 {
            let two = (second - 1) as usize;
            self.swap_seats();
            self.sample_input(InputSample { bits: sample.bits[two], pressed: sample.pressed[two], ms });
            self.swap_seats();
        } else if joinable {
            for device in 0..3u8 {
                if device + 1 != first && sample.pressed[device as usize] & FIRE != 0 {
                    self.devices |= (device + 1) << 4;
                    self.swap_seats();
                    self.join_ship();
                    // The joining press seats the ship; a held button fires next.
                    self.sample_input(InputSample { bits: sample.bits[device as usize], pressed: 0, ms });
                    self.swap_seats();
                    break;
                }
            }
        }
    }
    pub fn sample_paused_devices(&mut self, bits: &[u8; 3], ms: u16) {
        let first = self.devices & 15;
        let held = if first == 0 { bits[0] | bits[1] | bits[2] } else { bits[first as usize - 1] };
        self.sample_paused_input(held, ms);
        let second = self.devices >> 4;
        if second != 0 {
            self.swap_seats();
            self.sample_paused_input(bits[second as usize - 1], ms);
            self.swap_seats();
        }
    }
    /// Exchange the leading ship fields with `reserve` (coop.S natively,
    /// resident, so simulation and the HUD both use it): bring the other
    /// seat's ship to the front (call again to restore), so the second
    /// player's readouts come from the ordinary `hud`.
    #[inline(never)]
    pub fn swap_seats(&mut self) {
        {
            // SAFETY: `Game` is repr(C) and its leading fields match the
            // repr(C) `Ship` exactly (checked above): both regions are
            // `size_of::<Ship>()` bytes of plain integers and fieldless enums
            // that do not overlap.
            unsafe {
                let front = (self as *mut Self).cast::<u8>();
                let back = core::ptr::addr_of_mut!(self.reserve).cast::<u8>();
                for index in 0..core::mem::size_of::<Ship>() {
                    let byte = *front.add(index);
                    *front.add(index) = *back.add(index);
                    *back.add(index) = byte;
                }
            }
            self.swapped = !self.swapped;
        }
    }
    /// A second player is seated.
    #[inline(always)]
    pub fn coop(&self) -> bool {
        self.devices >> 4 != 0
    }
    /// One ship slot, or two while a second player is seated.
    #[inline(always)]
    fn ship_slots(&self) -> u8 {
        1 + self.coop() as u8
    }
    /// Ship `index` (0: first player, 1: second) if it is flying now.
    #[inline(always)]
    fn flying_ship(&self, index: u8) -> Option<&Ship> {
        let ship = if index == 0 { self.front() } else { &self.reserve };
        ship_flying(ship).then_some(ship)
    }
    /// The chase camera follows the flying ships' mean position, which
    /// simulation caches in `view` while a second player is seated.
    #[inline(always)]
    fn view_y(&self) -> f32 {
        if self.coop() { self.view[1] } else { self.player.y }
    }
    #[inline(always)]
    fn view_x(&self) -> f32 {
        if self.coop() { self.view[0] } else { self.player.x }
    }
    /// The reserve ship holds a seated player: the second player, or the
    /// first player while swapped.
    #[inline(always)]
    fn reserve_present(&self) -> bool {
        self.swapped || self.coop()
    }
    #[inline(always)]
    fn reserve_has_lives(&self) -> bool {
        self.reserve_present() && self.reserve.lives != 0
    }
    #[inline(always)]
    fn reserve_alive(&self) -> bool {
        self.reserve_has_lives() && self.reserve.respawn_ticks <= 0.0
    }
    fn ship_target(&self, select: u8) -> *const Vec3 {
        let second = self.reserve_alive()
            && (select & 1 != 0 || self.lives == 0 || self.respawn_ticks > 0.0);
        if second {
            &self.reserve.player
        } else {
            &self.player
        }
    }
    /// Bit 0: the first ship is flying within `radius` of `pos` (in X and Y);
    /// bit 1: likewise the second ship.
    #[inline(always)]
    fn ships_near(&self, pos: Vec3, radius: f32) -> u8 {
        ship_near(self.front(), &pos, radius) as u8
            | (self.coop() && ship_near(&self.reserve, &pos, radius)) as u8 * 2
    }
    #[inline(always)]
    fn front(&self) -> &Ship {
        // SAFETY: the leading fields are a `Ship` (checked above).
        unsafe { &*(self as *const Self).cast::<Ship>() }
    }
    /// Run `action` for the first ship (bit 0 of `ships`) and, swapped into
    /// front, the second (bit 1). Every two-ship operation goes through here.
    #[inline(never)]
    fn each_ship(&mut self, ships: u8, action: fn(&mut Game)) {
        if ships & 1 != 0 {
            action(self);
        }
        if ships & 2 != 0 {
            self.swap_seats();
            action(self);
            self.swap_seats();
        }
    }
    /// Bit 1 when a second player is seated (bit 0 is always the first).
    #[inline(always)]
    fn seated(&self) -> u8 {
        1 | self.coop() as u8 * 2
    }
    fn hit_ships(&mut self, ships: u8, amount: u8, pos: Vec3, dodge: bool) {
        self.hit_amount = amount;
        self.hit_at = pos;
        self.hit_dodge = dodge;
        self.each_ship(ships, hit_ship);
    }
    fn ship_down(&mut self) -> u8 {
        if self.lives == 0 && self.swapped {
            // A retired second player frees their seat to rejoin later.
            self.devices &= 15;
        }
        if !self.reserve_alive() {
            if self.reserve_present() {
                self.reserve.respawn_ticks = 75.0;
            }
            return if self.lives == 0 && !self.reserve_has_lives() { 2 } else { 0 };
        }
        if self.lives != 0 {
            self.respawn_ticks = 75.0;
        }
        1
    }
    fn update_ships(&mut self, bank: &AssetBank<'_>, fly: bool, beats: u8) {
        self.ship_bank = bank as *const AssetBank<'_> as usize;
        self.each_ship(self.seated(), if fly { fly_ship } else { settle_ship });
        // The camera frames the flying ships (their mean when both fly).
        let mut view = [self.player.x, self.player.y];
        if ship_flying(&self.reserve) && self.coop() {
            let second = [self.reserve.player.x, self.reserve.player.y];
            view = if ship_flying(self.front()) {
                [(view[0] + second[0]) / 2.0, (view[1] + second[1]) / 2.0]
            } else {
                second
            };
        }
        self.view = view;
        // Enemy fire alternates between the flying ships each beat.
        self.aim_turn = self.aim_turn.wrapping_add(beats);
        // SAFETY: `ship_target` returns one of this Game's ship positions.
        let aim = unsafe { *self.ship_target(self.aim_turn) };
        self.aim = [aim.x, aim.y];
    }
    /// Advance both ships' afterburners and the boosted travel clock.
    #[inline(never)]
    fn tick_boosts(&mut self) {
        self.each_ship(self.seated(), boost_ship);
        if self.boost_active() {
            self.extra_travel_ticks = wrap_clock(self.clock_after(self.extra_travel_ticks, 1.0), self.grid());
        }
    }
    /// Clearing a boss section awards each flying player a life.
    #[inline(never)]
    fn award_lives(&mut self) {
        let cap = if self.story_mode { 99 } else { 3 };
        {
            // Lives stay at most `cap` (99 in Story mode); a retired ship
            // (no lives) stays retired.
            if self.lives != 0 {
                self.lives = (self.lives + 1).min(cap);
            }
            if self.reserve_has_lives() {
                self.reserve.lives = (self.reserve.lives + 1).min(cap);
            }
        }
    }
    fn refill_ships(&mut self) {
        self.shield = 100;
        self.bombs = 3;
        if self.reserve_has_lives() {
            self.reserve.shield = 100;
            self.reserve.bombs = 3;
        }
    }
    fn join_ship(&mut self) {
        let now = self.reserve.controls.now;
        // SAFETY: the leading `size_of::<Ship>()` bytes are the ship fields
        // (checked above); all are integers, and all-zero is a valid state.
        unsafe {
            core::ptr::write_bytes((self as *mut Self).cast::<u8>(), 0, core::mem::size_of::<Ship>());
        }
        self.controls.now = now;
        self.controls.released_at = now;
        self.player = Vec3::new(if self.swapped { SECOND_SHIP_X } else { 0.0 }, 0.0, PLAYER_Z);
        self.shield = 100;
        self.bombs = 3;
        self.lives = self.start_lives;
        self.invulnerability = 50.0;
    }
    /// Keep held controls and charge timing current while paused, discarding
    /// actions and tap history so gestures cannot cross the pause boundary.
    #[inline(never)]
    pub fn sample_paused_input(&mut self, bits: u8, ms: u16) {
        self.controls.sample(InputSample {
            bits,
            pressed: 0,
            ms,
        });
        self.controls.clear_pending();
        self.controls.flags &= !FIRE_ARMED;
        self.controls.flags &= !LEFT_ARMED;
        self.controls.flags &= !RIGHT_ARMED;
    }
    /// Host inspection starts at a useful mission location without changing the
    /// production binary. Late encounter records are aged on the following tick.
    #[cfg(feature = "host-tools")]
    pub fn preview_at(section: u8, local_distance: u16) -> Self {
        let mut game = Self::new();
        game.reset_run();
        game.stage_id = section.min(assets::SEGMENT_COUNT - 1);
        game.stage_info = assets::preview_stage_info(game.stage_id);
        game.stage_ticks = (local_distance.min(29_999) / 8) as f32;
        game.spawn_segment = game.segment_index();
        game.invulnerability = 0.0;
        if game.stage_info.boss_kind != 0 && (local_distance / 8) as f32 >= game.boss_start_ticks() {
            game.boss_started = true;
            game.bosses[0].pos.z = 680.0;
        }
        game
    }
    /// Inspect a scenic bridge without replaying the preceding combat section.
    #[cfg(feature = "host-tools")]
    pub fn preview_transition(section: u8, elapsed_ticks: f32) -> Self {
        let section = section.min(assets::SEGMENT_COUNT - 2);
        let mut game = Self::new();
        game.reset_scene(Mode::Transition, section, SECTION_TICKS);
        game.stage_id = section;
        game.stage_info = assets::preview_stage_info(section);
        if elapsed_ticks >= TRANSITION_TICKS {
            game.mode = Mode::Playing;
            game.stage_id += 1;
            game.stage_ticks = 0.0;
            game.stage_info = assets::preview_stage_info(game.stage_id);
            game.spawn_segment = game.segment_index();
        } else {
            game.transition_ticks = elapsed_ticks;
        }
        game
    }
    /// Inspect the final carrier scene, medal reveal, and settled victory sway.
    #[cfg(feature = "host-tools")]
    pub fn preview_victory(elapsed_ticks: f32) -> Self {
        let mut game = Self::new();
        game.reset_scene(Mode::Victory, assets::SEGMENT_COUNT - 1, SECTION_TICKS);
        game.stage_id = assets::SEGMENT_COUNT - 1;
        game.stage_info = assets::preview_stage_info(game.stage_id);
        game.menu_ticks = elapsed_ticks.min(crate::victory::REVEAL_TICKS);
        game.ticks = elapsed_ticks;
        game.score = 24_000 / SCORE_UNIT as u16;
        game.shield = 76;
        game.bombs = 1;
        game.lives = 2;
        game.boss_started = true;
        game.boss_defeated = true;
        game.bosses[0].pos.z = 680.0;
        game.bosses[0].left = 0;
        game.bosses[0].right = 0;
        game.bosses[0].core = 0;
        game
    }
    /// Select terminal simulation independently of the active scene/model bank.
    #[inline(never)]
    pub fn simulation_profile(&self) -> u8 {
        if self.mode == Mode::Playing
            || (self.mode == Mode::Attract
                // Another whole tick fits before the hand-over (with the
                // tolerance `tick_nonplaying` uses to make it).
                && self.menu_ticks + self.dt < ATTRACT_TICKS - 1e-3
                && !self.menu_activity
                && self.controls.bits == 0)
        {
            self.stage_info.simulation_profile()
        } else {
            7
        }
    }
    #[inline(always)]
    pub fn mode(&self) -> Mode {
        self.mode
    }
    #[inline(always)]
    pub fn victory_ticks(&self) -> f32 {
        if self.mode == Mode::Victory {
            self.menu_ticks
        } else {
            0.0
        }
    }
    /// The animation clock, in beats.
    #[inline(always)]
    pub fn animation_ticks(&self) -> f32 {
        self.ticks
    }
    /// Continuous forward-motion clock for dust, in beats, independent of
    /// combat timing: the animation clock plus boosted travel.
    #[inline(always)]
    pub fn travel_time(&self) -> f32 {
        (self.ticks + self.extra_travel_ticks) % self.clock_period()
    }
    /// The scene camera's height.
    #[inline(always)]
    fn camera_y(&self) -> f32 {
        scene_camera_y(self.mode, self.view_y(), self.ticks)
    }
    /// The title's drift and bob: `sin` of the clock at one 256th of a turn
    /// every `1 << shift` beats, scaled to ±256.
    #[inline(always)]
    fn wave(&self, shift: u32) -> f32 {
        crate::math::sin256(self.ticks / (1u32 << shift) as f32)
    }
    /// The world travels at boost speed while either ship is boosting.
    #[inline(always)]
    pub fn boost_active(&self) -> bool {
        (self.controls.flags | self.reserve.controls.flags) & BOOST_ACTIVE != 0
    }
    /// The leading ship's own afterburner.
    #[inline(always)]
    fn ship_boost(&self) -> bool {
        self.controls.flags & BOOST_ACTIVE != 0
    }
    /// Run the simulation at `hz` ticks a second: 50 is the original, one
    /// 20 ms beat a tick; 120 lasts 5/12 of a beat a tick.
    pub fn set_tick_hz(&mut self, hz: u32) {
        assert!(hz > 0, "the simulation needs a tick rate");
        self.dt = 50.0 / hz as f32;
        self.hz = hz;
    }
    #[inline(always)]
    pub fn tick_hz(&self) -> u32 {
        self.hz
    }
    /// The exact length of a tick in beats, for the clocks' grid.
    #[inline(always)]
    fn grid(&self) -> f64 {
        50.0 / f64::from(self.hz)
    }
    /// The animation clock's period at this tick rate (see `clock_period`).
    #[inline(always)]
    pub(crate) fn clock_period(&self) -> f32 {
        clock_period(self.grid())
    }
    /// A timer (beats) counted down by one tick: it stays on the tick grid
    /// and lands on zero within a thousandth of a beat.
    #[inline(always)]
    fn count_down(&self, t: f32) -> f32 {
        let next = advance_clock(t, -self.dt, self.grid());
        if next <= 1e-3 { 0.0 } else { next }
    }
    /// A clock advanced by one tick at `speed` times its rate.
    #[inline(always)]
    fn clock_after(&self, clock: f32, speed: f32) -> f32 {
        advance_clock(clock, self.dt * speed, self.grid())
    }
    /// Beats one tick lasts.
    #[inline(always)]
    pub fn tick_beats(&self) -> f32 {
        self.dt
    }
    /// Rail units a beat: two while boosting.
    #[inline(always)]
    fn rail_speed(&self) -> f32 {
        1.0 + self.boost_active() as u8 as f32
    }
    /// Advance a rail clock by the current tick's travel, stopping at `end`.
    #[inline(always)]
    fn advance_rail(&self, clock: f32, end: f32) -> f32 {
        self.clock_after(clock, self.rail_speed()).min(end)
    }
    /// World units the scene approaches a beat.
    #[inline(always)]
    fn forward_speed(&self) -> f32 {
        SPEED * self.rail_speed()
    }
    // Resident: shared by all SIM tails without enlarging their common prefix.
    #[inline(never)]
    fn tick_boost(&mut self) {
        if !matches!(self.mode, Mode::Playing | Mode::Transition) {
            self.boost_cycle = 0.0;
            self.controls.flags &= !(BOOST_PENDING | BOOST_ACTIVE);
            return;
        }
        self.boost_cycle = self.count_down(self.boost_cycle);
        if self.controls.flags & BOOST_PENDING != 0 && self.boost_cycle <= 0.0 {
            self.boost_cycle = BOOST_TICKS + BOOST_COOLDOWN_TICKS;
            self.sound_player(Effect::Roll);
        }
        self.controls.flags &= !BOOST_PENDING;
        self.controls.flags &= !BOOST_ACTIVE;
        if self.boost_cycle > BOOST_COOLDOWN_TICKS {
            self.controls.flags |= BOOST_ACTIVE;
        }
    }
    #[inline(never)]
    fn boost_gauge(&self) -> u8 {
        if self.ship_boost() {
            ((self.boost_cycle - BOOST_COOLDOWN_TICKS) * 255.0 / BOOST_TICKS) as u8
        } else {
            ((BOOST_COOLDOWN_TICKS - self.boost_cycle) * 255.0 / BOOST_COOLDOWN_TICKS) as u8
        }
    }
    #[inline(never)]
    pub fn segment_index(&self) -> u8 {
        self.stage_id
    }
    /// Progress for native monitor publication before the presentation overlay loads.
    #[inline(always)]
    pub fn local_distance(&self) -> u16 {
        (self.stage_ticks * 8.0) as u16
    }
    #[inline(always)]
    pub fn stage_info(&self) -> StageInfo {
        self.stage_info
    }
    /// One authored flat plane per enabled level, expressed in camera space.
    /// Orbital crossings and the ascent move their scenery away from this plane.
    #[inline(always)]
    pub fn shadow_ground_y(&self) -> Option<f32> {
        if SHADOW_LEVELS[(self.stage_id / 8) as usize] & (1 << (self.stage_id & 7)) == 0
            || (self.mode == Mode::Transition
                && (self.stage_info.bridge_profile == 3
                    || self.stage_info.theme >= assets::FIRST_ORBITAL_THEME))
            || (self.mode == Mode::Victory && self.menu_ticks >= crate::victory::FADE_TICKS)
        {
            None
        } else {
            Some(-105.0 - self.camera_y())
        }
    }
    /// Black separates shadows from the Space Carrier's gray flight deck.
    #[inline(always)]
    pub fn shadow_color(&self) -> u8 {
        if self.stage_id == 16 {
            0
        } else {
            crate::shadow::SHADOW_COLOR
        }
    }
    /// Bind only a validated page belonging to the current checkpoint. Native
    /// callers do this before selecting the model bank and simulation image.
    #[inline(never)]
    pub fn bind_stage(&mut self, segment: &Segment<'_>) {
        if segment.index() == self.stage_id {
            self.stage_info = segment.stage_info();
        }
    }
    /// Outgoing section and traveled rail units; the incoming checkpoint opens on exit.
    #[inline(never)]
    pub fn transition_progress(&self) -> Option<(u8, f32)> {
        if self.mode == Mode::Transition {
            Some((self.segment_index(), self.transition_ticks))
        } else {
            None
        }
    }
    /// Local scenery clock in rail units. The scenery supplies the repeating
    /// world phase.
    #[inline(never)]
    pub fn scenery_ticks(&self) -> f32 {
        self.stage_ticks + self.transition_ticks
    }
    #[inline(never)]
    pub fn scenery_camera_y(&self) -> f32 {
        self.camera_y()
    }
    /// Sky color follows the active mission section in every camera mode.
    #[inline(never)]
    pub fn sky_color(&self) -> u8 {
        let color = crate::scenery::sky_color(
            self.stage_info.theme,
            self.transition_progress()
                .map(|(_, elapsed)| (self.stage_info.next_theme, elapsed)),
        );
        if self.mode == Mode::Victory {
            return crate::victory::fade_color(color, self.menu_ticks);
        }
        color
    }
    #[inline(never)]
    pub fn hud(&self) -> Hud {
        Hud {
            mode: self.mode,
            story_mode: self.story_mode,
            menu_music: if self.menu_soundtrack {
                MenuMusicStatus::Soundtrack
            } else if self.menu_music_track == crate::digital::Track::GalacticDash as u8 {
                MenuMusicStatus::Victory
            } else {
                MenuMusicStatus::Title
            },
            shield: self.shield,
            bombs: self.bombs,
            lives: self.lives,
            charge: self.controls.charge(),
            boost: self.boost_gauge(),
            boost_active: self.ship_boost(),
            score: self.score,
            distance: self.local_distance(),
            section: self.segment_index(),
            roll_ticks: self.roll_ticks,
            boss_shield: self.boss_health(),
            boss_kind: self.stage_info.boss_kind,
            victory_ticks: self.victory_ticks(),
        }
    }
    /// Toggle playlist playback without affecting the scene or inactivity timer.
    /// Inlined so the native PIXELS keyboard scan needs no other overlay.
    #[inline(always)]
    pub fn toggle_menu_music(&mut self) {
        if matches!(self.mode, Mode::Title | Mode::Attract) {
            self.menu_soundtrack = !self.menu_soundtrack;
            if !self.menu_soundtrack {
                self.menu_music_track = crate::digital::Track::HammondRocker as u8;
            }
        }
    }
    /// Physical comma/period edges select a song only in playlist menus.
    #[inline(always)]
    pub fn step_menu_music(&mut self, previous: bool) {
        if self.menu_soundtrack_enabled() {
            let track = crate::digital::Track::from_id(self.menu_music_track)
                .unwrap_or(crate::digital::Track::HammondRocker);
            // Both indices are bounded by the bool and validated Track enum.
            self.menu_music_track = unsafe {
                *MENU_TRACK_NEIGHBORS.get_unchecked(previous as usize).get_unchecked(track as usize)
            } as u8;
        }
    }
    #[inline(always)]
    pub fn menu_soundtrack_enabled(&self) -> bool {
        self.menu_soundtrack && matches!(self.mode, Mode::Title | Mode::Attract)
    }
    /// AUDIO publishes only completed automatic handoffs, before rendering.
    #[inline(always)]
    pub fn sync_menu_music(&mut self, track: crate::digital::Track) {
        if self.menu_soundtrack_enabled() {
            self.menu_music_track = track as u8;
        }
    }
    /// Menus preview recordings directly; gameplay retains its scene mapping.
    #[inline(always)]
    pub fn menu_music_override(&self) -> u8 {
        if matches!(self.mode, Mode::Title | Mode::Attract) {
            self.menu_music_track
        } else {
            255
        }
    }
    /// Change the next run's life allowance from the title screen only.
    /// Inlined into the native PIXELS keyboard scan without an overlay call.
    #[inline(always)]
    pub fn toggle_story_mode(&mut self) {
        if self.mode == Mode::Title {
            self.story_mode = !self.story_mode;
            self.menu_activity = true;
        }
    }
    #[inline(never)]
    pub fn music_state(&self) -> MusicState {
        match self.mode {
            // The title and complete attract tour share one uninterrupted track.
            Mode::Title | Mode::Attract => {
                if self.menu_music_track == crate::digital::Track::GalacticDash as u8 {
                    MusicState::Victory
                } else {
                    MusicState::Title
                }
            }
            // Keep the final battle music through the fade, then start the
            // reward track with the first visible medal frame.
            Mode::Victory if self.menu_ticks >= crate::victory::FADE_TICKS => MusicState::Victory,
            Mode::GameOver => MusicState::Defeat,
            Mode::Transition if self.stage_info.bridge_profile == 3 => {
                MusicState::from_cue(19).unwrap()
            }
            _ => MusicState::from_cue(if self.boss_started {
                match self.stage_info.boss_kind {
                    4 => 12,
                    5 => 20,
                    kind => 9 + kind,
                }
            } else {
                self.stage_info.music_cue
            })
            .unwrap_or(MusicState::Lowlands),
        }
    }
    #[inline(never)]
    pub fn pop_audio(&mut self) -> Option<AudioEvent> {
        if self.audio_len == 0 {
            return None;
        }
        let head = self.audio_head & (AUDIO_CAPACITY as u8 - 1);
        let e = self.audio[head as usize];
        self.audio_head = (head + 1) & (AUDIO_CAPACITY as u8 - 1);
        self.audio_len -= 1;
        Some(e)
    }
    /// Drain the latest request after simulation catch-up. A later reset cancels
    /// an earlier bomb, while a bomb after a reset starts a fresh effect.
    #[inline(never)]
    pub fn take_presentation_event(&mut self) -> PresentationEvent {
        let event = self.presentation_event;
        self.presentation_event = PresentationEvent::None;
        event
    }
    // Resident queue writer: shared by SIM and its encounter/terminal tails,
    // leaving room for damage feedback in the composed simulation overlay.
    #[inline(never)]
    fn sound(&mut self, effect: Effect, pan: i8) {
        // Keep the live previews audible as music only.
        if self.mode == Mode::Attract {
            return;
        }
        let event = AudioEvent { effect, pan };
        crate::audio::queue_events(&mut self.audio, self.audio_head, &mut self.audio_len, event);
    }
    /// Sample the source's screen side at onset; the IRQ keeps its assigned chip.
    #[inline(always)]
    fn sound_at(&mut self, effect: Effect, x: f32, z: f32) {
        self.sound(effect, crate::audio::spatial_pan(x, z));
    }
    #[inline(never)]
    fn sound_player(&mut self, effect: Effect) {
        // The ship and its muzzle (Z=180/198) share the same center band,
        // |x| < 10. Player movement changes X/Y only.
        let x = self.player.x;
        let pan = if x.abs() < 10.0 { 0 }
                  else if x < 0.0 { -100 } else { 100 };
        self.sound(effect, pan);
    }
    #[inline(always)]
    fn reset_run(&mut self) {
        // Launch timing varies on hardware; keep the seed fixed through deaths
        // and stage changes so checkpoint retries retain their enemy layout.
        let clock = self.controls.now;
        // An odd increment cannot be zero, even when the clock repeats.
        let seed = self
            .encounter_seed
            .wrapping_add((clock as u8 ^ (clock >> 8) as u8) | 1);
        self.reset_scene(Mode::Playing, 0, 0.0);
        self.encounter_seed = seed;
        self.invulnerability = 50.0;
        // Every run starts with the starting device alone: whichever device
        // pressed fire in the menu takes the first seat (`sample_devices`),
        // so co-op seats are chosen afresh on each restart; others may join.
        self.devices &= 15;
    }
    #[inline(never)]
    fn reset_scene(&mut self, mode: Mode, stage_id: u8, stage_ticks: f32) {
        let bits = self.controls.bits;
        let now = self.controls.now;
        let menu_music_track = self.menu_music_track;
        let menu_soundtrack = self.menu_soundtrack;
        let story_mode = self.story_mode;
        let encounter_seed = self.encounter_seed;
        let devices = self.devices;
        self.reset_in_place();
        self.devices = devices;
        self.menu_music_track = menu_music_track;
        self.menu_soundtrack = menu_soundtrack;
        self.story_mode = story_mode;
        self.lives = if story_mode { 99 } else { 3 };
        self.start_lives = self.lives;
        self.encounter_seed = encounter_seed;
        self.presentation_event = PresentationEvent::Reset;
        self.mode = mode;
        self.stage_ticks = stage_ticks;
        self.stage_id = stage_id;
        #[cfg(any(test, feature = "host-tools"))]
        {
            self.stage_info = assets::preview_stage_info(self.stage_id);
        }
        self.spawn_segment = self.segment_index();
        self.controls.bits = bits;
        self.controls.now = now;
        self.controls.released_at = now;
    }
    #[inline(always)]
    fn reset_in_place(&mut self) {
        // Every field is an integer, float, bool, or fieldless enum, so a
        // bulk clear is a valid start; restore the enums with raw writes
        // before accessing the value again. The tick length belongs to the
        // platform, not to a run.
        let (dt, hz) = (self.dt, self.hz);
        // SAFETY: all-zero bytes are a valid value for every integer, float
        // and bool field; the enum fields are written before any read.
        unsafe {
            let game = self as *mut Self;
            core::ptr::write_bytes(game.cast::<u8>(), 0, core::mem::size_of::<Self>());
            core::ptr::addr_of_mut!((*game).mode).write(Mode::Title);
            core::ptr::addr_of_mut!((*game).presentation_event).write(PresentationEvent::None);
            let audio = core::ptr::addr_of_mut!((*game).audio).cast::<AudioEvent>();
            for index in 0..AUDIO_CAPACITY {
                audio.add(index).write(AudioEvent {
                    effect: Effect::Fire,
                    pan: 0,
                });
            }
        }
        self.dt = dt;
        self.hz = hz;
        self.player.z = PLAYER_Z;
        self.menu_music_track = crate::digital::Track::HammondRocker as u8;
        self.shield = 100;
        self.bombs = 3;
        self.lives = 3;
        self.start_lives = 3;
        self.reset_bosses();
        self.stage_info = StageInfo::FIRST;
        self.missile_rng = MISSILE_SEED;
    }
    /// Prepare damage feedback once after simulation catch-up, before drawing
    /// a frame. Render methods remain read-only so repeated captures agree.
    /// Each phase gets ten beats from its first rendered frame; catch-up
    /// may extend a phase, but cannot skip white or the normal-color recovery.
    #[inline(never)]
    pub fn prepare_damage_feedback_frame(&mut self) {
        let elapsed = (self.ticks - self.damage_feedback_tick)
            .rem_euclid(self.clock_period())
            .min(ENEMY_HIT_FLASH_TICKS);
        self.damage_feedback_tick = self.ticks;
        for flash in &mut self.actor_hit_flash_ticks {
            advance_enemy_hit_flash(flash, elapsed);
        }
        for boss in &mut self.bosses {
            advance_enemy_hit_flash(&mut boss.flash, elapsed);
        }
    }
    #[inline(never)]
    fn damage_actor(&mut self, index: usize, damage: u8) -> u8 {
        let previous = self.actors[index].hp;
        let hp = previous.saturating_sub(damage);
        self.actors[index].hp = hp;
        if hp < previous && self.actor_hit_flash_ticks[index] <= 0.0 {
            self.actor_hit_flash_ticks[index] = ENEMY_HIT_FLASH_PENDING;
        }
        hp
    }
    /// One simulation step of `tick_beats()` beats. Feed every captured input
    /// sample first. `bank` must belong to `segment_index()` before this step.
    /// If the step changes stages, select the new bank and call `bind_stage`
    /// with its checked segment before querying stage metadata, rendering, or
    /// taking another step.
    #[inline(never)]
    pub fn tick(&mut self, segment: &Segment<'_>, bank: &AssetBank<'_>) {
        self.bind_stage(segment);
        self.tick_boosts();
        self.ticks = wrap_clock(self.clock_after(self.ticks, 1.0), self.grid());
        let beats = self.clock_beats().count() as u8;
        if self.simulation_profile() == 7 {
            self.tick_nonplaying(bank, beats);
            return;
        }
        if self.mode == Mode::Playing {
            let next = self.advance_rail(self.stage_ticks, SECTION_TICKS);
            if next >= SECTION_TICKS
                && self.stage_id + 1 < assets::SEGMENT_COUNT
                && (self.stage_info.boss_kind == 0 || self.boss_defeated)
            {
                // Retire outgoing hazards before handling this tick's live
                // controls. Player projectiles and gestures remain intact.
                self.stage_ticks = SECTION_TICKS;
                self.mode = Mode::Transition;
                self.transition_ticks = 0.0;
                if self.stage_info.boss_kind != 0 {
                    self.award_lives();
                }
                self.actors = [Actor::EMPTY; ACTORS];
                self.actor_hit_flash_ticks = [0.0; ACTORS];
                self.bosses[0].flash = 0.0;
                self.damage_feedback_tick = self.ticks;
                self.missile_targets = [0; SHOTS];
                self.pickups = [Pickup::EMPTY; 4];
                for shot in &mut self.shots {
                    if shot.kind == 2 {
                        *shot = Shot::EMPTY;
                    }
                }
                self.update_ships(bank, true, beats);
                self.update_shots(bank);
                self.update_explosions();
                return;
            }
        } else {
            self.menu_ticks = self.clock_after(self.menu_ticks, 1.0);
        }
        let splitting = self.boss_split_ticks > 0.0;
        self.update_ships(bank, self.mode == Mode::Playing, beats);
        if self.boss_split_ticks > 0.0 {
            if splitting { self.advance_boss_split(); }
            self.update_explosions();
            return;
        }
        self.stage_ticks = self.advance_rail(self.stage_ticks, SECTION_TICKS);
        let section = self.segment_index();
        if self.spawn_segment != section {
            self.spawn_segment = section;
            self.spawn_cursor = 0;
            self.repeat_spawn_cursor = 0;
        }
        if segment.index() == section && bank.level() == section {
            self.spawn_encounters(segment, bank);
        }
        self.update_actors(bank);
        self.update_boss();
        self.update_shots(bank);
        self.update_pickups();
        self.update_explosions();
        if self.mode == Mode::Playing
            && self.stage_id == assets::SEGMENT_COUNT - 1
            && self.stage_ticks >= SECTION_TICKS
            && self.boss_defeated
        {
            self.mode = Mode::Victory;
            self.boost_cycle = 0.0;
            self.controls.flags &= !BOOST_ACTIVE;
            self.menu_music_track = crate::digital::Track::GalacticDash as u8;
            self.menu_ticks = 0.0;
            self.shots = [Shot::EMPTY; SHOTS];
            self.missile_targets = [0; SHOTS];
            self.sound(Effect::Pickup, 0);
        }
    }
    /// The whole beats of the animation clock this tick crossed.
    #[inline(always)]
    fn clock_beats(&self) -> core::ops::RangeInclusive<i32> {
        beats_crossed(self.ticks - self.dt, self.ticks)
    }
    #[inline(never)]
    fn tick_nonplaying(&mut self, bank: &AssetBank<'_>, beats: u8) {
        match self.mode {
            Mode::Title => {
                if self.controls.flags & START_PENDING != 0 {
                    self.reset_run();
                } else if self.menu_activity || self.controls.bits != 0 {
                    self.menu_ticks = 0.0;
                } else {
                    self.menu_ticks = self.clock_after(self.menu_ticks, 1.0);
                    if self.menu_ticks >= ATTRACT_TICKS - 1e-3 {
                        self.reset_scene(Mode::Attract, 0, 0.0);
                    }
                }
                self.menu_activity = false;
                self.controls.clear_pending();
                return;
            }
            Mode::Attract => {
                if self.menu_activity || self.controls.bits != 0 {
                    // Consume the wake-up gesture. A held button remains held
                    // on the title, so only a fresh fire edge starts a run.
                    self.reset_scene(Mode::Title, 0, 0.0);
                    return;
                }
                self.menu_ticks = self.clock_after(self.menu_ticks, 1.0);
                if self.menu_ticks >= ATTRACT_TICKS - 1e-3 {
                    let next = match self.stage_id {
                        0 => 1,
                        1 => 6,
                        6 => 10,
                        10 => 12,
                        12 => 14,
                        14 => 16,
                        _ => assets::SEGMENT_COUNT,
                    };
                    if next < assets::SEGMENT_COUNT {
                        self.reset_scene(Mode::Attract, next, 0.0);
                    } else {
                        self.reset_scene(Mode::Title, 0, 0.0);
                    }
                    return;
                }
                self.stage_ticks = self.clock_after(self.stage_ticks, 1.0);
            }
            Mode::Victory | Mode::GameOver => {
                self.tick_terminal();
            }
            Mode::Respawning => {
                self.update_explosions();
                self.respawn_ticks = self.count_down(self.respawn_ticks);
                if self.respawn_ticks <= 0.0 {
                    self.respawn();
                }
                // Neither seat's gestures survive the wait.
                self.controls.clear_pending();
                self.reserve.controls.clear_pending();
                return;
            }
            Mode::Transition => {
                self.update_ships(bank, true, beats);
                self.update_shots(bank);
                self.update_explosions();
                self.transition_ticks = self.advance_rail(self.transition_ticks, TRANSITION_TICKS);
                if self.transition_ticks >= TRANSITION_TICKS {
                    self.transition_ticks = 0.0;
                    self.mode = Mode::Playing;
                    self.stage_id += 1;
                    self.stage_ticks = 0.0;
                    #[cfg(any(test, feature = "host-tools"))]
                    {
                        self.stage_info = assets::preview_stage_info(self.stage_id);
                    }
                    self.spawn_segment = self.segment_index();
                    self.spawn_cursor = 0;
                    self.repeat_spawn_cursor = 0;
                    self.boss_started = false;
                    self.bosses[0].flash = 0.0;
                    self.damage_feedback_tick = self.ticks;
                    self.boss_defeated = false;
                    self.reset_bosses();
                }
                return;
            }
            Mode::Playing => unreachable!(),
        }
    }
    #[inline(never)]
    fn tick_terminal(&mut self) {
        if self.mode == Mode::Victory && self.menu_ticks < crate::victory::REVEAL_TICKS {
            // Consume every reveal gesture, including the tick that reaches the
            // result screen. A held fire button cannot skip or restart it.
            self.menu_ticks = self.clock_after(self.menu_ticks, 1.0).min(crate::victory::REVEAL_TICKS);
        } else if self.controls.flags & START_PENDING != 0 {
            if self.mode == Mode::Victory {
                self.reset_scene(Mode::Title, 0, 0.0);
            } else {
                self.reset_run();
            }
        }
        self.controls.clear_pending();
    }
    #[inline(never)]
    fn update_player_controls(&mut self, bank: &AssetBank<'_>) {
        // Timers count beats; steering and fresh presses act on every tick.
        let dt = self.dt;
        self.invulnerability = self.count_down(self.invulnerability);
        self.hit_flash_ticks = self.count_down(self.hit_flash_ticks);
        self.roll_ticks = self.count_down(self.roll_ticks);
        self.roll_cooldown = self.count_down(self.roll_cooldown);
        // Held fire repeats every five beats exactly: the tick that ends the
        // cooldown keeps the part of the tick it overshot by for the next
        // shot; a cooldown that ran out earlier holds at zero.
        self.shot_cooldown = if self.shot_cooldown > 1e-3 { self.shot_cooldown - dt } else { 0.0 };
        if self.controls.roll_pending != 0 && self.roll_cooldown <= 0.0 {
            self.roll_direction = self.controls.roll_pending;
            self.roll_ticks = ROLL_TICKS;
            self.roll_cooldown = 50.0;
            self.sound_player(Effect::Roll);
        }
        self.move_player();
        if self.boss_split_ticks > 0.0 { return; }
        if self.controls.flags & SHOT_PENDING != 0 {
            self.fire_player(self.controls.shot_charge);
            self.shot_cooldown = 5.0;
        } else if self.controls.bits & FIRE != 0 && self.shot_cooldown <= 1e-3 {
            self.fire_player(0);
            self.shot_cooldown += 5.0;
        }
        if self.controls.flags & BOMB_PENDING != 0 && self.bombs > 0 {
            self.bomb(bank);
        }
    }
    /// The assisted flight model (flight.rs): the stick commands a velocity,
    /// the barrel roll adds a sideways push while it spins, and the hull banks
    /// and pitches with the manoeuvre.
    #[inline(never)]
    fn move_player(&mut self) {
        let push = if self.roll_ticks > 0.0 {
            self.roll_direction
        } else {
            0
        };
        let bits = (self.controls.bits & !BOOST) | if self.ship_boost() { BOOST } else { 0 };
        flight::step(&mut self.player, &mut self.flight, bits, push, self.dt * BEAT_SECONDS);
    }
    #[inline(never)]
    fn fire_player(&mut self, charge: u8) {
        let damage = 1 + (charge as u16 * 3 / 255) as u8;
        self.add_shot(Shot {
            pos: Vec3::new(self.player.x, self.player.y, PLAYER_Z + 18.0),
            dx: 0.0,
            dy: 0.0,
            damage,
            kind: if charge == 255 { 3 } else { 1 },
        });
        self.sound_player(
            if charge == 255 {
                Effect::MissileLaunch
            } else {
                Effect::Fire
            },
        );
    }
    #[inline(never)]
    fn add_shot(&mut self, shot: Shot) {
        let slot = if let Some(slot) = self.shots.iter().position(|s| s.kind == 0) {
            slot
        } else if shot.kind == 1 || shot.kind == 3 {
            if let Some(slot) = self.shots.iter().position(|s| s.kind == 2) {
                slot
            } else if shot.kind == 3 {
                // A fully charged shot must not disappear in a saturated pool.
                // Prefer replacing an ordinary laser nearest its range limit;
                // only an artificial all-missile pool replaces another missile.
                let kind = if self.shots.iter().any(|s| s.kind == 1) {
                    1
                } else {
                    3
                };
                let mut farthest = 0;
                let mut z = f32::MIN;
                for (i, s) in self.shots.iter().enumerate() {
                    if s.kind == kind && s.pos.z > z {
                        farthest = i;
                        z = s.pos.z;
                    }
                }
                farthest
            } else {
                return;
            }
        } else {
            return;
        };
        self.shots[slot] = shot;
        // The lock starts empty; bit 7 records a second-player shot.
        self.missile_targets[slot] = (self.swapped as u8) << 7;
    }
    #[inline(never)]
    fn enemy_shot(&mut self, position: Vec3) {
        self.enemy_attack(position, 1);
    }
    #[inline(never)]
    fn enemy_attack(&mut self, position: Vec3, pattern: u8) {
        let dz = (position.z - PLAYER_Z).max(32.0);
        // In co-op, successive ticks aim at alternate live ships.
        let [x, y] = self.aim;
        let dx = enemy_velocity(x, position.x, dz);
        let dy = enemy_velocity(y, position.y, dz);
        // Enemy shots only use empty slots. Fill those slots in one pass,
        // retaining center/left/right priority when a fan only partly fits.
        let mut remaining = if pattern == 2 { 3u8 } else { 1 };
        let mut spread = 0.0f32;
        for index in 0u8..SHOTS as u8 {
            if self.shots[index as usize].kind != 0 {
                continue;
            }
            self.set_missile_lock(index as usize, 0);
            self.shots[index as usize] = Shot {
                pos: position,
                dx: (dx + spread).clamp(-8.0, 8.0),
                dy,
                damage: 6,
                kind: 2,
            };
            remaining -= 1;
            if remaining == 0 {
                break;
            }
            spread = if remaining == 2 { -2.0 } else { 2.0 };
        }
        self.sound_at(Effect::EnemyFire, position.x, position.z);
    }
    #[inline(never)]
    fn spawn_encounters(&mut self, segment: &Segment<'_>, bank: &AssetBank<'_>) {
        let local = self.stage_ticks * 8.0;
        loop {
            let original = segment.spawn_distance(self.spawn_cursor, 0);
            let repeat = segment.spawn_distance(self.repeat_spawn_cursor, ENEMY_REPEAT_DISTANCE);
            // Original records win ties, including a delayed segment handoff.
            let repeated = repeat < original;
            let distance = if repeated { repeat } else { original };
            if distance as f32 > local {
                break;
            }
            let token = if repeated {
                let index = self.repeat_spawn_cursor;
                self.repeat_spawn_cursor += 1;
                index | 0x80
            } else {
                let index = self.spawn_cursor;
                self.spawn_cursor += 1;
                index
            };
            let spawn = segment.spawn(token & 0x7f);
            if (self.stage_info.boss_kind == 0 || !self.boss_defeated) && self.boss_phase == 0 {
                let enemy = matches!(spawn.kind, assets::FIGHTER | assets::DIVER | assets::TURRET);
                if enemy || !repeated {
                    self.spawn_encounter(spawn, local - distance as f32, bank, token);
                }
            }
        }
    }
    #[inline(never)]
    fn spawn_encounter(&mut self, mut spawn: Spawn, late: f32, bank: &AssetBank<'_>, token: u8) {
        let mut z = 1800.0;
        if matches!(spawn.kind, assets::FIGHTER | assets::DIVER | assets::TURRET) {
            // A local stream makes layouts independent of kills, rendering,
            // missile targeting, or encounters skipped during a late handoff.
            let mut random =
                self.encounter_seed ^ self.stage_id.rotate_left(3) ^ token.rotate_left(1);
            random = placement_random(random);
            // Flying formations include close side passes around the lens.
            // Ground units retain their mounted positions and original limits.
            let lateral_limit = if spawn.kind == assets::TURRET { 115 } else { 180 };
            spawn.x = spawn
                .x
                .saturating_add(i16::from(random & 31) - 16)
                .clamp(-lateral_limit, lateral_limit);
            random = placement_random(random);
            if spawn.kind != assets::TURRET {
                spawn.y = spawn
                    .y
                    .saturating_add(i16::from(random & 31) - 16)
                    .clamp(-55, 90);
            }
            random = placement_random(random);
            z += f32::from(random & 127) - 64.0;
        }
        self.spawn_actor_at(spawn, late, bank, z);
    }
    #[cfg(test)]
    fn spawn_actor(&mut self, spawn: Spawn, late: f32, bank: &AssetBank<'_>) {
        self.spawn_actor_at(spawn, late, bank, 1800.0);
    }
    /// `late`: world units the rail has passed the encounter's position by.
    #[inline(never)]
    fn spawn_actor_at(&mut self, spawn: Spawn, late: f32, bank: &AssetBank<'_>, z: f32) {
        // Handles host inspection and a delayed segment handoff without replaying
        // an entire section's expired encounters at once.
        if late >= 1600.0 {
            return;
        }
        let (x, y) = (f32::from(spawn.x), f32::from(spawn.y));
        if spawn.kind == assets::CRYSTAL {
            // Where it is at the tick's end, before this tick's update moves it.
            let z = z - late + self.forward_speed() * self.dt;
            self.add_pickup(
                Vec3::new(x, y, z),
                if spawn.flags & 1 != 0 { 2 } else { 1 },
            );
            return;
        }
        if !matches!(
            spawn.kind,
            assets::FIGHTER | assets::DIVER | assets::TURRET | assets::BUILDING | assets::ROCK
        ) {
            return;
        }
        let spec = bank.enemy(spawn.kind);
        let obstacle = matches!(spawn.kind, assets::BUILDING | assets::ROCK);
        if !obstacle && spec.hp == 0 {
            return;
        }
        let hp = if spawn.flags & assets::SMALL_DEBRIS != 0 {
            2
        } else if obstacle {
            255
        } else {
            spec.hp
        };
        if let Some(slot) = self.actors.iter().position(|a| a.kind == 0) {
            // A reused slot is a new target, never an inherited lock.
            let target = slot as u8 + 1;
            for lock in &mut self.missile_targets {
                // Bit 7 credits the shot's owner; keep it for a live shot.
                if *lock & 0x7f == target { *lock &= 0x80; }
            }
            let mut actor = Actor {
                pos: Vec3::new(x, y, z),
                origin_x: x,
                origin_y: y,
                age: 0.0,
                kind: spawn.kind,
                hp,
                flags: spawn.flags,
                approach_speed: if obstacle { self.forward_speed() }
                    else { f32::from(spec.speed) + self.forward_speed() - SPEED },
            };
            // It entered when the rail reached its record, `late` world units
            // ago: fly it through those beats with its own motion, so it is
            // where it belongs at this tick's end whatever the tick length.
            let beats = late / self.forward_speed();
            let mut attack = 0;
            if beats > 0.0 {
                actor.age = beats;
                actor.pos.z -= (self.forward_speed() - SPEED) * beats;
                if obstacle {
                    actor.pos.z -= SPEED * beats;
                } else {
                    // SAFETY: `ship_target` returns one of this Game's ship positions.
                    let target = unsafe { *self.ship_target(slot as u8) };
                    let start = actor.pos.z;
                    attack = (self.motion())(&mut actor, &target, slot as u8, beats, 0.0, start);
                }
            }
            self.actors[slot] = actor;
            // A gate it crossed while catching up fires now, as it would
            // have on the tick it fell in.
            if attack != 0 {
                self.enemy_attack(actor_center_sim(&actor, bank), attack);
            }
            self.newborn |= 1 << slot;
            self.actor_hit_flash_ticks[slot] = 0.0;
        }
    }
    /// The current stage's enemy patterns.
    fn motion(&self) -> enemies::Motion {
        match self.stage_info.enemy_profile {
            0 => enemies::enemy_lowlands,
            1 => enemies::enemy_canyon,
            2 => enemies::enemy_fortress,
            _ => enemies::enemy_carrier,
        }
    }
    fn update_actors(&mut self, bank: &AssetBank<'_>) {
        self.update_actors_with(bank, self.motion());
    }
    #[inline(always)]
    fn update_actors_with(&mut self, bank: &AssetBank<'_>, step: enemies::Motion) {
        let dt = self.dt;
        for i in 0..ACTORS {
            let mut a = self.actors[i];
            if a.kind == 0 || self.newborn & (1 << i) != 0 {
                continue;
            }
            let born = a.age;
            a.age += dt;
            let obstacle = matches!(a.kind, assets::BUILDING | assets::ROCK);
            let old_z = a.pos.z;
            a.pos.z -= (self.forward_speed() - SPEED) * dt;
            let attack = if obstacle {
                a.pos.z -= SPEED * dt;
                0
            } else {
                // SAFETY: `ship_target` returns one of this Game's ship positions.
                let target = unsafe { *self.ship_target(i as u8) };
                step(&mut a, &target, i as u8, dt, born, old_z)
            };
            a.approach_speed = ((old_z - a.pos.z) / dt).clamp(0.0, 31.0);
            if attack != 0 {
                self.enemy_attack(actor_center_sim(&a, bank), attack);
            }
            let radius = if a.small_debris() {
                18.0
            } else if obstacle {
                36.0
            } else {
                f32::from(bank.enemy(a.kind).ram_radius)
            };
            let rammed = if self.mode == Mode::Playing
                && (a.pos.z - PLAYER_Z).abs()
                    < if a.small_debris() {
                        16.0
                    } else if obstacle {
                        32.0
                    } else {
                        ENEMY_RAM_DEPTH
                    }
            {
                self.ships_near(actor_center_sim(&a, bank), radius)
            } else {
                0
            };
            if rammed != 0 {
                a.kind = 0;
                self.hit_ships(rammed, 15, a.pos, false);
                self.explode(a.pos, 8);
            } else if a.pos.z < ACTOR_RETIRE_Z {
                a.kind = 0;
            }
            self.actors[i] = a;
        }
        self.newborn = 0;
    }
    fn update_boss(&mut self) {
        self.update_boss_for(match self.stage_info.boss_kind {
            4 => 3,
            5 => 2,
            kind => kind,
        });
    }
    #[inline(always)]
    fn boss_start_ticks(&self) -> f32 {
        if self.stage_info.boss_kind >= 4 {
            SPACE_BOSS_START_TICKS
        } else {
            BOSS_START_TICKS
        }
    }
    #[inline(never)]
    fn update_boss_for(&mut self, kind: u8) {
        if kind == 0 || self.boss_defeated {
            return;
        }
        let arriving = self.stage_ticks >= self.boss_start_ticks();
        if !(self.boss_started || arriving) {
            return;
        }
        // Arriving, it moves only for the part of the tick since the rail
        // reached its start.
        let beats = if self.boss_started {
            self.dt
        } else {
            ((self.stage_ticks - self.boss_start_ticks()) / self.rail_speed()).clamp(0.0, self.dt)
        };
        if !self.boss_started { self.sound(Effect::BossArrival, 0); }
        self.boss_started = true;
        if self.boss_split_ticks > 0.0 { return; }
        if self.boss_phase == 0 { self.bosses[0].pos.z = (self.bosses[0].pos.z - 8.0 * beats).max(680.0); }
        // The attack cadence counts whole beats of the clock.
        let divisor = self.boss_divisor();
        for index in 0..self.boss_count() {
            let boss = self.bosses[index];
            if boss.core == 0 || boss.pos.z > 900.0 { continue; }
            let exposed = boss.exposed();
            let rate = if kind == 1 { 50 } else if kind == 2 { 45 } else if exposed { 25 } else { 40 };
            let offset = index as i32 * 11;
            let pulse = self.clock_beats().map(|beat| enemies::boss_pulse(beat + offset, rate)).max().unwrap_or(0);
            if pulse == 0 { continue; }
            let side = pulse == 2;
            if exposed {
                let mut pos = boss.part_position(2, divisor);
                let x = (14 * assets::BOSS_SCALE) as f32 / divisor;
                pos.x += if side { x } else { -x };
                self.enemy_shot(pos);
                if kind == 1 {
                    pos.x += if side { -2.0 * x } else { 2.0 * x };
                    self.enemy_shot(pos);
                }
            } else {
                for part in 0..2 {
                    let alive = if part == 0 { boss.left } else { boss.right } != 0;
                    if alive && (kind == 3 || (part == 1) == side) {
                        let mut pos = boss.part_position(part, divisor);
                        // Miniature reactors are flat diamonds; fire from their centers.
                        if self.boss_phase == 0 {
                            pos.y += (18 * assets::BOSS_SCALE) as f32;
                            pos.z -= (28 * assets::BOSS_SCALE) as f32;
                        }
                        self.enemy_attack(pos, if kind == 2 { 2 } else { 1 });
                    }
                }
            }
        }
    }
    #[inline(never)]
    fn update_shots(&mut self, bank: &AssetBank<'_>) {
        for i in 0..SHOTS {
            let mut s = self.shots[i];
            if s.kind == 0 {
                continue;
            }
            if s.kind == 3 {
                let mut target = self.missile_lock(i);
                self.steer_missile(&mut s, &mut target, bank);
                self.set_missile_lock(i, target);
            }
            let old_z = s.pos.z;
            let dt = self.dt;
            s.pos.x += s.dx * dt;
            s.pos.y += s.dy * dt;
            s.pos.z += dt * match s.kind {
                1 => 48.0,
                3 => 32.0,
                _ => -18.0 - (self.forward_speed() - SPEED),
            };
            if s.pos.z > 2400.0
                || s.pos.z < crate::render::NEAR
                || s.pos.x.abs() > 1000.0
                || s.pos.y.abs() > 600.0
            {
                s.kind = 0;
            }
            let hostile_hit;
            if s.kind == 1 || s.kind == 3 {
                // Credit the second player's projectiles to their own ship.
                let second = self.missile_targets[i] & 0x80 != 0;
                if second {
                    self.swap_seats();
                }
                if let Some(a) = self.shot_target(old_z, &s.pos, bank) {
                    let missile = s.kind == 3;
                    s.kind = 0;
                    let destroyed = if self.actors[a].hp == 255 {
                        self.explode(s.pos, 15);
                        false
                    } else {
                        self.damage_actor(a, s.damage) == 0
                    };
                    if destroyed {
                        self.kill_actor(a, bank);
                    } else {
                        let pos = self.actors[a].pos;
                        self.sound_at(if missile { Effect::MissileImpact } else { Effect::EnemyHit }, pos.x, pos.z);
                    }
                }
                if s.kind != 0 {
                    if let Some(effect) = self.hit_boss(old_z, &s) {
                        s.kind = 0;
                        if effect != Effect::BossExplosion
                            || self.bosses[..self.boss_count()].iter().any(|boss| boss.core > 0) {
                            self.sound_at(effect, s.pos.x, s.pos.z);
                        } else {
                            // Protect the cleared wave before later hostile slots run.
                            // New children still wait until every projectile is stored.
                            self.clear_hostile_shots();
                            // Settle the wave while the second player's ship
                            // is in front, so the clear bonus is theirs.
                            if second { self.check_boss_death(); }
                        }
                        if effect == Effect::BossExplosion { self.explode(s.pos, 7); }
                    }
                }
                if second {
                    self.swap_seats();
                }
            } else if self.mode == Mode::Playing
                && s.kind == 2
                && swept_z(old_z, s.pos.z, PLAYER_Z, 10.0)
                && {
                    hostile_hit = self.ships_near(s.pos, 12.0);
                    hostile_hit != 0
                }
            {
                s.kind = 0;
                // A rolling ship deflects the shot instead of taking damage.
                self.hit_ships(hostile_hit, s.damage, s.pos, true);
            }
            self.shots[i] = s;
            if s.kind == 0 {
                self.set_missile_lock(i, 0);
            }
        }
        if self.boss_started { self.check_boss_death(); }
    }
    /// The first actor slot, in slot order, that a player shot or missile at
    /// `pos` hits after moving from depth `old_z`.
    #[inline(always)]
    fn shot_target(&self, old_z: f32, pos: &Vec3, bank: &AssetBank<'_>) -> Option<usize> {
        {
            for a in 0..ACTORS {
                let target = &self.actors[a];
                if target.kind == 0 {
                    continue;
                }
                let radius = if target.small_debris() {
                    18.0
                } else if matches!(target.kind, assets::ROCK | assets::BUILDING) {
                    35.0
                } else {
                    f32::from(bank.enemy(target.kind).shot_radius)
                };
                if swept_z(old_z, pos.z, target.pos.z, radius)
                    && close_xy(*pos, actor_center_sim(target, bank), radius)
                {
                    return Some(a);
                }
            }
            None
        }
    }
    #[inline(always)]
    fn missile_lock(&self, index: usize) -> u8 { self.missile_targets[index] & 0x7f }
    #[inline(always)]
    fn set_missile_lock(&mut self, index: usize, target: u8) {
        self.missile_targets[index] = (self.missile_targets[index] & 0x80) | target;
    }
    fn missile_candidate(
        &self,
        position: Vec3,
        id: u8,
        bank: &AssetBank<'_>,
    ) -> Option<(Vec3, f32)> {
        let (target, closing) = if (1..=ACTORS as u8).contains(&id) {
            let actor = self.actors[id as usize - 1];
            let spec = bank.enemy(actor.kind);
            if actor.kind == 0 || actor.hp == 0 || (spec.hp == 0 && !actor.small_debris()) {
                return None;
            }
            (
                Vec3 {
                    y: actor.pos.y
                        + if actor.small_debris() {
                            10.0
                        } else {
                            f32::from(spec.center_y)
                        },
                    ..actor.pos
                },
                32.0 + actor.approach_speed,
            )
        } else {
            if !self.boss_started || self.boss_defeated || self.boss_split_ticks > 0.0
                || !(13..=24).contains(&id) { return None; }
            let index = (id - 13) as usize / 3;
            let part = (id - 13) % 3;
            if index >= self.boss_count() { return None; }
            let boss = self.bosses[index];
            if boss.core == 0 || match part {
                0 => boss.left == 0,
                1 => boss.right == 0,
                _ => !boss.exposed(),
            } { return None; }
            (boss.part_position(part, self.boss_divisor()),
             if self.boss_phase == 0 && boss.pos.z > 680.0 { 40.0 } else { 32.0 })
        };
        if target.z - position.z > 0.0 {
            Some((target, closing))
        } else {
            None
        }
    }
    #[inline(never)]
    fn missile_target(
        &mut self,
        position: Vec3,
        target: &mut u8,
        bank: &AssetBank<'_>,
    ) -> Option<(Vec3, f32)> {
        if let Some(candidate) = self.missile_candidate(position, *target, bank) {
            return Some(candidate);
        }
        *target = 0;
        let mut count = 0;
        for id in 1..=24 {
            count += u8::from(self.missile_candidate(position, id, bank).is_some());
        }
        if count == 0 {
            return None;
        }
        let mut rank = 0;
        if count > 1 {
            if self.missile_rng == 0 {
                self.missile_rng = MISSILE_SEED;
            }
            loop {
                self.missile_rng =
                    (self.missile_rng >> 1) ^ if self.missile_rng & 1 != 0 { 0xb8 } else { 0 };
                // Each nonzero high nibble appears 16 times per LFSR cycle.
                // Reject zero and out-of-range values instead of modulo bias.
                let draw = self.missile_rng >> if count <= 15 { 4 } else { 3 };
                if draw != 0 && draw <= count {
                    rank = draw - 1;
                    break;
                }
            }
        }
        for id in 1..=24 {
            if let Some(candidate) = self.missile_candidate(position, id, bank) {
                if rank == 0 {
                    *target = id;
                    return Some(candidate);
                }
                rank -= 1;
            }
        }
        None
    }
    #[inline(never)]
    fn steer_missile(&mut self, shot: &mut Shot, target: &mut u8, bank: &AssetBank<'_>) {
        {
            // A held lock is followed every tick. Picking a new one draws
            // from `missile_rng`, so it happens once a beat (on the tick
            // that crosses one) at every tick rate, so its candidates are the
            // same; until then an unlocked missile straightens out, as with
            // no target.
            let aim = if self.clock_beats().is_empty() {
                let held = self.missile_candidate(shot.pos, *target, bank);
                if held.is_none() {
                    *target = 0;
                }
                held
            } else {
                self.missile_target(shot.pos, target, bank)
            };
            let (dx, dy) =
                if let Some((target, closing)) = aim {
                    let dz = (target.z - shot.pos.z).max(closing);
                    (
                        missile_velocity(target.x - shot.pos.x, closing, dz),
                        missile_velocity(target.y - shot.pos.y, closing, dz),
                    )
                } else {
                    (0.0, 0.0)
                };
            // Guidance turns the missile by up to one unit a beat a beat.
            let turn = self.dt;
            shot.dx += (dx - shot.dx).clamp(-turn, turn);
            shot.dy += (dy - shot.dy).clamp(-turn, turn);
        }
    }
    #[inline(never)]
    fn kill_actor(&mut self, index: usize, bank: &AssetBank<'_>) {
        let a = self.actors[index];
        self.actors[index].kind = 0;
        self.explode(a.pos, 7);
        self.sound_at(Effect::EnemyExplosion, a.pos.x, a.pos.z);
        if a.kind == assets::ROCK {
            self.score = self.score.saturating_add(25 / SCORE_UNIT as u16);
            return;
        } else {
            // Enemy specs are baked in score units.
            self.score = self.score.saturating_add(bank.enemy(a.kind).score);
            self.kills = self.kills.wrapping_add(1);
            // Keep the 15-kill cadence independent of the wrapping total and
            // consume the milestone even when the three-bomb inventory is full.
            self.bomb_kills += 1;
            if self.bomb_kills & 15 == 15 {
                self.bomb_kills &= 0xf0;
                self.bombs = (self.bombs + 1).min(3);
            }
            if a.flags & 1 != 0 {
                self.add_pickup(a.pos, 2);
            } else if self.kills % 8 == 0 {
                self.add_pickup(a.pos, 1);
            }
        }
    }
    // Shared retirement stays outside the tightly packed simulation profiles.
    #[inline(never)]
    fn clear_hostile_shots(&mut self) {
        for shot in &mut self.shots {
            if shot.kind == 2 { shot.kind = 0; }
        }
    }
    #[inline(never)]
    fn bomb(&mut self, bank: &AssetBank<'_>) {
        if self.boss_split_ticks > 0.0 { return; }
        self.bombs -= 1;
        self.presentation_event = PresentationEvent::Bomb;
        self.sound(Effect::Bomb, 0);
        self.clear_hostile_shots();
        for i in 0..ACTORS {
            if self.actors[i].kind == assets::ROCK
                && self.stage_info.theme >= assets::FIRST_ORBITAL_THEME
            {
                self.kill_actor(i, bank);
            } else if self.actors[i].kind != 0 && self.actors[i].hp != 255 {
                if self.damage_actor(i, 8) == 0 {
                    self.kill_actor(i, bank);
                }
            }
        }
        if self.boss_started && !self.boss_defeated && self.boss_split_ticks <= 0.0 {
            let count = self.boss_count();
            for boss in &mut self.bosses[..count] {
                if boss.core == 0 { continue; }
                let open = boss.exposed();
                damage_boss_part(&mut boss.left, 8, &mut boss.flash);
                damage_boss_part(&mut boss.right, 8, &mut boss.flash);
                if open { damage_boss_part(&mut boss.core, 8, &mut boss.flash); }
            }
            self.check_boss_death();
        }
        self.explode(Vec3::new(0.0, 0.0, 400.0), 1);
    }
    #[inline(never)]
    fn damage_player(&mut self, amount: u8) {
        if self.invulnerability > 0.0 || self.mode != Mode::Playing {
            return;
        }
        let previous_shield = self.shield;
        self.shield = self.shield.saturating_sub(amount);
        self.invulnerability = 35.0;
        self.hit_flash_ticks = 35.0;
        if self.presentation_event != PresentationEvent::Bomb {
            self.presentation_event = PresentationEvent::Hit;
        }
        if self.shield != 0 {
            self.sound_player(if previous_shield > 25 && self.shield <= 25 { Effect::LowShield }
                       else { Effect::PlayerHit });
        }
        if self.shield == 0 {
            self.boost_cycle = 0.0;
            self.controls.flags &= !BOOST_ACTIVE;
            self.lives = self.lives.saturating_sub(1);
            self.explode(self.player, 7);
            self.sound(Effect::PlayerDeath, 0);
            match self.ship_down() {
                1 => {}
                2 => self.mode = Mode::GameOver,
                _ => {
                    self.mode = Mode::Respawning;
                    self.respawn_ticks = 75.0;
                }
            }
            // A held fire button cannot dismiss the result or trigger a restart.
            self.controls.clear_pending();
        }
    }
    #[inline(never)]
    fn respawn(&mut self) {
        self.presentation_event = PresentationEvent::Reset;
        self.stage_ticks = 0.0;
        self.transition_ticks = 0.0;
        self.spawn_segment = self.segment_index();
        self.spawn_cursor = 0;
        self.repeat_spawn_cursor = 0;
        self.actors = [Actor::EMPTY; ACTORS];
        self.actor_hit_flash_ticks = [0.0; ACTORS];
        self.bosses[0].flash = 0.0;
        self.damage_feedback_tick = self.ticks;
        self.shots = [Shot::EMPTY; SHOTS];
        self.missile_targets = [0; SHOTS];
        self.pickups = [Pickup::EMPTY; 4];
        self.explosions = [Explosion::EMPTY; 6];
        self.each_ship(self.seated(), reset_ship);
        self.mode = Mode::Playing;
        self.boss_started = false;
        self.boss_defeated = false;
        self.reset_bosses();
    }
    fn reset_ship(&mut self) {
        self.player = Vec3::new(if self.swapped { SECOND_SHIP_X } else { 0.0 }, 0.0, PLAYER_Z);
        self.flight = Flight::ZERO;
        self.boost_cycle = 0.0;
        self.controls.flags &= !BOOST_ACTIVE;
        self.shield = 100;
        self.invulnerability = 100.0;
        self.hit_flash_ticks = 0.0;
        self.roll_ticks = 0.0;
        self.roll_cooldown = 0.0;
        self.shot_cooldown = 0.0;
        self.respawn_ticks = 0.0;
        self.bombs = self.bombs.max(1);
        self.controls.flags &= !FIRE_ARMED;
        self.controls.flags &= !LEFT_ARMED;
        self.controls.flags &= !RIGHT_ARMED;
        self.controls.released_at = self.controls.now;
        self.controls.cached_charge = 0;
    }
    // Both callers run in SIM; use its shared helper image to leave resident
    // space for the camera transform and raster sprite interrupt.
    #[inline(never)]
    fn add_pickup(&mut self, pos: Vec3, kind: u8) {
        // Admit every third bomb from either scripted spawns or enemy drops.
        if kind == 2 {
            self.bomb_kills += 16;
            if self.bomb_kills < 48 {
                return;
            }
            self.bomb_kills &= 15;
        }
        if let Some(p) = self.pickups.iter_mut().find(|p| p.kind == 0) {
            *p = Pickup { pos, kind };
        }
    }
    #[inline(never)]
    fn update_pickups(&mut self) {
        let speed = self.forward_speed() * self.dt;
        let pull = PICKUP_MAGNET_SPEED * self.dt;
        for i in 0..self.pickups.len() {
            let mut p = self.pickups[i];
            if p.kind == 0 {
                continue;
            }
            p.pos.z -= speed;
            if self.mode == Mode::Playing {
                let depth = p.pos.z - PLAYER_Z;
                if (0.0..=PICKUP_MAGNET_DEPTH).contains(&depth) {
                    let near = self.ships_near(p.pos, PICKUP_MAGNET_RANGE);
                    if near != 0 {
                        // Move the visible pickup gently toward the (first) ship,
                        // leaving the collection hitbox unchanged and allowing
                        // steering to outrun it.
                        let ship = if near & 1 != 0 { self.player } else { self.reserve.player };
                        p.pos.x = magnet_coordinate(p.pos.x, ship.x, pull);
                        p.pos.y = magnet_coordinate(p.pos.y, ship.y, pull);
                    }
                }
                if depth.abs() <= 24.0 {
                    let collected = self.ships_near(p.pos, 28.0);
                    if collected != 0 {
                        self.pickups[i].kind = 0;
                        self.collect_pickup(p.kind, if collected & 1 != 0 { 1 } else { 2 });
                        self.sound_at(Effect::Pickup, p.pos.x, p.pos.z);
                        continue;
                    }
                }
            }
            // Camera-facing pickups are flat: once behind the near plane they
            // cannot be drawn, so the slot is released there.
            if p.pos.z < crate::render::NEAR {
                p.kind = 0;
            }
            self.pickups[i] = p;
        }
    }
    /// Award the collected pickup `hit_amount` (1 shield, 2 bomb) to `ships`.
    #[inline(never)]
    fn collect_pickup(&mut self, kind: u8, ships: u8) {
        self.hit_amount = kind;
        self.each_ship(ships, collect_ship);
    }
    // Resident leaf shared by combat, damage, and terminal simulation.
    #[inline(never)]
    fn explode(&mut self, pos: Vec3, color: u8) {
        let index = self
            .explosions
            .iter()
            .position(|e| e.ticks <= 0.0)
            .unwrap_or((self.ticks as usize) % 6);
        self.explosions[index] = Explosion {
            pos,
            ticks: EXPLOSION_TICKS,
            color,
        };
    }
    #[inline(never)]
    fn update_explosions(&mut self) {
        let speed = self.forward_speed() * self.dt;
        for i in 0..self.explosions.len() {
            if self.explosions[i].ticks > 0.0 {
                self.explosions[i].ticks = self.count_down(self.explosions[i].ticks);
                self.explosions[i].pos.z -= speed;
            }
        }
    }
    /// Emit only constant-color triangles. The host and C64 use the same scene.
    /// Host reference ordering: foreground commands precede scenery at equal depth.
    /// Call `prepare_damage_feedback_frame` after catch-up before rendering.
    pub fn render(
        &self,
        sink: &mut impl GeometrySink,
        bank: &AssetBank<'_>,
        segment: &Segment<'_>,
    ) {
        if self.mode == Mode::Victory {
            struct Fade<'a, S> {
                sink: &'a mut S,
                ticks: f32,
            }
            impl<S: GeometrySink> GeometrySink for Fade<'_, S> {
                fn checkpoint(&self) -> Option<crate::render::Checkpoint> {
                    self.sink.checkpoint()
                }
                fn rollback(&mut self, checkpoint: crate::render::Checkpoint) {
                    self.sink.rollback(checkpoint);
                }
                fn scenery_last(&mut self, prefix: u16) {
                    self.sink.scenery_last(prefix);
                }
                fn begin_mesh(&mut self) {
                    self.sink.begin_mesh();
                }
                fn backdrop(&mut self, piece: crate::Backdrop) -> bool {
                    self.sink.backdrop(match piece {
                        crate::Backdrop::Peak { points, color, drift } => crate::Backdrop::Peak { points, color: crate::victory::fade_color(color, self.ticks), drift },
                        crate::Backdrop::Body { body, centre, radius, .. } => crate::Backdrop::Body { body, centre, radius, fade: self.ticks },
                    })
                }
                fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, color: u8, flags: u8) {
                    self.sink.triangle(
                        a,
                        b,
                        c,
                        crate::victory::fade_color(color, self.ticks),
                        flags,
                    );
                }
            }
            let mut world = Fade {
                sink,
                ticks: self.menu_ticks,
            };
            self.render_world(&mut world, bank, segment);
            self.render_medal(sink, bank);
        } else {
            self.render_world(sink, bank, segment);
        }
    }
    /// Complete host scene with optional downward shadows. Scratch belongs to
    /// the caller and may be reused or released as soon as this method returns.
    pub fn render_with_shadows(
        &self,
        renderer: &mut crate::render::Renderer,
        frame: &mut crate::shadow::ShadowFrame,
        bank: &AssetBank<'_>,
        segment: &Segment<'_>,
    ) {
        struct Scenery<'a> {
            renderer: &'a mut crate::render::Renderer,
            frame: &'a mut crate::shadow::ShadowFrame,
        }
        impl GeometrySink for Scenery<'_> {
            fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, color: u8, flags: u8) {
                self.renderer.triangle(a, b, c, color, flags);
            }
            fn shadow_enabled(&self) -> bool {
                true
            }
            fn shadow_caster(&mut self, caster: crate::shadow::Caster) {
                self.frame.push_caster(caster);
            }
        }
        frame.reset();
        let Some(ground_y) = self.shadow_ground_y() else {
            self.render(renderer, bank, segment);
            frame.finish_without_shadows(renderer);
            return;
        };
        self.render_scenery(&mut Scenery { renderer, frame }, segment);
        let prefix = renderer.triangle_count;
        self.render_foreground(renderer, bank, crate::detail::foreground_limit().min(renderer.remaining_commands()));
        renderer.scenery_last(prefix);
        if self.mode == Mode::Victory {
            renderer.fade_scene(self.menu_ticks);
            self.render_medal(renderer, bank);
        }
        self.collect_shadow_casters(frame, bank);
        frame.render(renderer, ground_y, self.shadow_color());
    }

    /// Collect only value descriptors: the shadow overlay never calls geometry
    /// or scenery code after their execution windows have been replaced.
    #[inline(never)]
    pub fn collect_shadow_casters(
        &self,
        frame: &mut crate::shadow::ShadowFrame,
        bank: &AssetBank<'_>,
    ) {
        use crate::shadow::Caster;
        if self.shadow_ground_y().is_none() {
            return;
        }
        let camera_y = self.camera_y();
        // Insert important gameplay objects ahead of the already-collected decorations.
        let mut priority = 0u8;
        if matches!(
            self.mode,
            Mode::Playing | Mode::Transition | Mode::Title | Mode::Victory
        ) {
            for ship in 0..self.ship_slots() {
                if let Some(ship) = self.flying_ship(ship) {
                    priority += u8::from(frame.insert_caster(
                        priority,
                        shadow_model(bank, assets::PLAYER, ship.player, false, camera_y),
                    ));
                }
            }
        }
        if self.mode == Mode::Victory {
            return;
        }
        if self.mode != Mode::Transition {
            if self.boss_started && !self.boss_defeated {
                priority += u8::from(frame.insert_caster(
                    priority,
                    shadow_model(
                        bank,
                        assets::CARRIER,
                        Vec3::new(0.0, 0.0, self.bosses[0].pos.z),
                        false,
                        camera_y,
                    ),
                ));
            }
            for actor in &self.actors {
                if actor.kind != 0
                    && actor.pos.z >= ACTOR_RETIRE_Z
                    && (matches!(actor.kind, assets::FIGHTER | assets::DIVER)
                        || (self.stage_info.theme >= assets::FIRST_ORBITAL_THEME
                            && actor.kind == assets::ROCK))
                {
                    let position = if actor.kind == assets::ROCK {
                        actor_center(*actor, bank)
                    } else {
                        actor.pos
                    };
                    priority += u8::from(frame.insert_caster(
                        priority,
                        shadow_model(bank, actor.kind, position, actor.small_debris(), camera_y),
                    ));
                }
            }
        }
        for pickup in &self.pickups {
            if pickup.kind != 0 {
                let (half_x, half_z, shape) = if pickup.kind == 1 {
                    (13.0, 13.0, 3)
                } else {
                    (16.0, 12.0, 4)
                };
                let caster = Caster {
                    center: Vec3 {
                        y: pickup.pos.y - camera_y,
                        ..pickup.pos
                    },
                    half_x,
                    half_z,
                    shape,
                };
                frame.insert_caster(frame.caster_count(), caster);
            }
        }
        for shot in &self.shots {
            if shot.kind != 0 {
                let radius = if shot.kind == 2 {
                    ENEMY_SHOT_RADIUS
                } else {
                    3.0 + f32::from(shot.damage)
                };
                let caster = Caster {
                    center: Vec3 {
                        y: shot.pos.y - camera_y,
                        ..shot.pos
                    },
                    half_x: radius,
                    half_z: radius,
                    shape: 3,
                };
                frame.insert_caster(frame.caster_count(), caster);
            }
        }
    }
    /// Runtime sinks budget projected commands. Plain captures retain authoring
    /// order and are deliberately not used to predict projection capacity.
    fn render_world(
        &self,
        sink: &mut impl GeometrySink,
        bank: &AssetBank<'_>,
        segment: &Segment<'_>,
    ) {
        if sink.checkpoint().is_some() {
            self.render_scenery(sink, segment);
            let prefix = sink.checkpoint().unwrap().triangle_count;
            self.render_foreground(sink, bank, crate::detail::foreground_limit().min(256 - prefix));
            sink.scenery_last(prefix);
        } else {
            self.render_foreground(sink, bank, crate::detail::foreground_limit());
            self.render_scenery(sink, segment);
        }
    }
    #[inline(never)]
    pub fn render_medal(&self, sink: &mut impl GeometrySink, bank: &AssetBank<'_>) {
        // Match the ship's sink type so native meshes share one bounded
        // transform/vertex-cache implementation in the geometry prefix.
        let mut budget = SceneBudget {
            sink,
            count: 0,
            limit: 174,
            camera_y: 0.0,
            color_override: 0,
            extra_flags: 0,
        };
        let checkpoint = budget.begin_group();
        crate::victory::emit(&mut budget, bank, self.menu_ticks, self.ticks);
        budget.finish_group(checkpoint);
    }
    /// Screen position of the aiming dot at a fixed distance along the current
    /// straight laser path. Hull attitude and homing targets do not steer it.
    /// The level-name splash temporarily hides it until the banner clears.
    /// Native callers run this in SHADOW while the shared projector is loaded.
    #[inline(never)]
    pub fn reticle_position(&self) -> Option<(f32, f32)> {
        if !matches!(self.mode, Mode::Playing | Mode::Transition)
            || crate::hud::sector_banner_active(self.mode, self.local_distance())
        {
            return None;
        }
        // In co-op the dot moves to the second ship while the first is down.
        let ship = if self.coop() && !ship_flying(self.front()) { &self.reserve } else { self.front() };
        let point = Vec3::new(ship.player.x, ship.player.y - self.camera_y(), crate::reticle::DISTANCE);
        Some(crate::projection::project(point))
    }
    /// Draw prepared foreground state without advancing presentation timers.
    /// Call `prepare_damage_feedback_frame` once before drawing a new frame.
    #[inline(never)]
    pub fn render_foreground(
        &self,
        sink: &mut impl GeometrySink,
        bank: &AssetBank<'_>,
        foreground_limit: u16,
    ) {
        if self.mode == Mode::Victory && self.menu_ticks >= crate::victory::FADE_TICKS {
            return;
        }
        // Prioritize player, boss, projectiles and pickups before distant detail.
        // The limit counts accepted commands, including near-plane splits.
        let mut budget = SceneBudget {
            sink,
            count: 0,
            limit: foreground_limit.min(crate::detail::foreground_limit()),
            // An elevated chase camera separates the nearby ship from targets
            // on its firing line. Menus float around their authored framing.
            // Follow a quarter of vertical movement so the lowest banked hull
            // stays above the cockpit while neutral targets remain exposed.
            camera_y: self.camera_y(),
            color_override: 0,
            extra_flags: 0,
        };
        let sink = &mut budget;
        if matches!(
            self.mode,
            Mode::Playing | Mode::Transition | Mode::Title | Mode::Victory
        ) {
            for index in 0..self.ship_slots() {
            let Some(ship) = self.flying_ship(index) else { continue };
            let checkpoint = sink.begin_group();
            let (roll, white) = self.ship_appearance(ship);
            sink.extra_flags = TERRAIN_CLEAR_GEOMETRY | crate::PLAYER_GEOMETRY;
            // White while flashing, else the second ship's palette ($80).
            sink.color_override = if white { 1 } else if index == 1 { 0x80 } else { 0 };
            emit_mesh(
                sink,
                bank,
                assets::PLAYER,
                ship.player,
                0.0,
                self.ship_pitch(ship),
                roll,
                false,
            );
            sink.color_override = 0;
            // Each flat exhaust has an explicit underside for high climbs.
            let exhaust = self.ship_exhaust(ship);
            let ship = ship.player;
            for x in [-11.0, 11.0] {
                let p = Vec3::new(ship.x + x, ship.y - 3.0, PLAYER_Z - 20.0);
                let left = Vec3 { x: p.x - 3.0, ..p };
                let right = Vec3 { x: p.x + 3.0, ..p };
                let tip = Vec3 {
                    z: p.z - (exhaust & 255) as f32,
                    ..p
                };
                tri(sink, left, right, tip, (exhaust >> 8) as u8);
                tri(sink, right, left, tip, (exhaust >> 8) as u8);
            }
            sink.finish_group(checkpoint);
            }
        }
        sink.extra_flags = 0;
        if self.mode == Mode::Victory {
            return;
        } else if self.mode == Mode::Transition {
            self.render_effects(sink);
        } else {
            self.render_combat(sink, bank);
        }
    }
    #[inline(never)]
    fn render_effects(&self, sink: &mut SceneBudget<'_, impl GeometrySink>) {
        for s in &self.shots {
            if s.kind != 0 {
                let checkpoint = sink.begin_group();
                diamond(
                    sink,
                    s.pos,
                    if s.kind == 2 {
                        ENEMY_SHOT_RADIUS
                    } else {
                        3.0 + f32::from(s.damage)
                    },
                    if s.kind == 2 {
                        7
                    } else if s.damage > 1 {
                        7
                    } else {
                        3
                    },
                );
                sink.finish_group(checkpoint);
            }
        }
        for p in &self.pickups {
            let checkpoint = sink.begin_group();
            if p.kind == 1 {
                shield_pickup(sink, p.pos);
            } else if p.kind != 0 {
                bomb_pickup(sink, p.pos);
            }
            sink.finish_group(checkpoint);
        }
        for e in &self.explosions {
            if e.ticks > 0.0 {
                let checkpoint = sink.begin_group();
                // It grows three units a beat.
                diamond(sink, e.pos, 4.0 + (EXPLOSION_TICKS - e.ticks) * 3.0, e.color);
                sink.finish_group(checkpoint);
            }
        }
    }
    // Native scenic flights load only the shared GEOMETRY prefix. This tail
    // remains reachable exclusively while the complete combat overlay is loaded.
    #[inline(never)]
    fn render_combat(&self, sink: &mut SceneBudget<'_, impl GeometrySink>, bank: &AssetBank<'_>) {
        self.render_bosses(sink, bank);
        self.render_effects(sink);
        for (i, a) in self.actors.iter().enumerate() {
            if a.kind != 0 && a.pos.z >= ACTOR_RETIRE_Z {
                let reserve = self.actors[i + 1..]
                    .iter()
                    .filter(|actor| actor.kind != 0 && actor.pos.z >= ACTOR_RETIRE_Z)
                    .count() as u16
                    * 2;
                let limit = sink.limit;
                sink.color_override =
                    u8::from(self.actor_hit_flash_ticks[i] > ENEMY_HIT_FLASH_TICKS);
                // Ground hazards and mounted enemies stay visible over terrain,
                // including their shallow embedded bases and diamond proxies.
                // Orbital hazards and boss-mounted units keep normal ordering.
                sink.extra_flags = if self.stage_info.theme < assets::FIRST_ORBITAL_THEME
                    && (matches!(a.kind, assets::ROCK | assets::BUILDING)
                        || (a.kind == assets::TURRET && self.stage_info.boss_kind == 0))
                {
                    TERRAIN_CLEAR_GEOMETRY
                } else {
                    0
                };
                sink.limit = limit.saturating_sub(reserve);
                let mut proxy = (a.pos.z > 1200.0 && !crate::detail::full())
                    || (sink.sink.checkpoint().is_none()
                        && sink.count + bank.face_count(a.kind) as u16 > sink.limit);
                if !proxy {
                    let checkpoint = sink.begin_group();
                    // Rolling enemies turn two 256ths of a turn a beat.
                    let roll = if bank.enemy(a.kind).render_mode == 1 {
                        crate::math::turns256(a.age * 2.0)
                    } else {
                        0.0
                    };
                    // Rotate space rocks around their scaled center, preserving
                    // collision alignment while keeping terrestrial meshes still:
                    // one 256th of a turn every two beats.
                    let space_rock = self.stage_info.theme >= assets::FIRST_ORBITAL_THEME
                        && a.kind == assets::ROCK;
                    let pitch = if space_rock { crate::math::turns256(a.age / 2.0) } else { 0.0 };
                    let position = if space_rock {
                        actor_center(*a, bank)
                    } else {
                        a.pos
                    };
                    emit_mesh(
                        sink,
                        bank,
                        a.kind,
                        position,
                        0.0,
                        pitch,
                        roll,
                        a.small_debris(),
                    );
                    proxy = !sink.finish_group(checkpoint);
                }
                if proxy {
                    let checkpoint = sink.begin_group();
                    if self.stage_info.theme == 4
                        && matches!(a.kind, assets::FIGHTER | assets::DIVER)
                    {
                        cave_flyer_proxy(sink, bank, a.kind, a.pos);
                    } else {
                        actor_proxy(
                            sink,
                            bank,
                            a.kind,
                            actor_center(*a, bank),
                            if a.kind == assets::FIGHTER {
                                assets::enemy_scaled(22) as f32
                            } else if a.kind <= bank.enemy_count() {
                                assets::enemy_scaled(18) as f32
                            } else if a.small_debris() {
                                9.0
                            } else {
                                18.0
                            },
                        );
                    }
                    sink.finish_group(checkpoint);
                }
                sink.limit = limit;
                sink.extra_flags = 0;
                sink.color_override = 0;
            }
        }
    }
    /// Stage unprojected scenery exactly as the native frame does. Backdrop
    /// records carry STATIC_SKY; `Renderer::project_scenery` applies the sky
    /// parallax when it replays them, so staging has no camera state.
    #[inline(never)]
    pub fn stage_scenery(&self, sink: &mut crate::scenery::SceneSink<'_>, segment: &Segment<'_>) {
        if self.mode == Mode::Victory && self.menu_ticks >= crate::victory::FADE_TICKS {
            return;
        }
        crate::scenery::emit(
            sink,
            segment,
            self.scenery_ticks(),
            self.segment_index(),
            self.transition_progress(),
            self.scenery_camera_y(),
            matches!(self.mode, Mode::Title | Mode::Attract),
        );
    }
    /// Host reference: scenery as it reaches the projector, sky parallax
    /// included, in staging order.
    pub fn render_scenery(&self, sink: &mut impl GeometrySink, segment: &Segment<'_>) {
        struct SkyDrift<'a, S: ?Sized> {
            sink: &'a mut S,
            parallax: [f32; 2],
        }
        impl<S: GeometrySink + ?Sized> GeometrySink for SkyDrift<'_, S> {
            fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, color: u8, flags: u8) {
                let mut points = [a, b, c];
                crate::render::drift_sky(&mut points, flags, self.parallax[0], self.parallax[1]);
                self.sink
                    .triangle(points[0], points[1], points[2], color, flags);
            }
            fn shadow_enabled(&self) -> bool {
                self.sink.shadow_enabled()
            }
            fn shadow_caster(&mut self, caster: crate::shadow::Caster) {
                self.sink.shadow_caster(caster);
            }
            fn begin_mesh(&mut self) {
                self.sink.begin_mesh();
            }
            fn backdrop(&mut self, piece: crate::Backdrop) -> bool {
                self.sink.backdrop(match piece {
                    // A skyline's peaks are the sky's: they drift with it.
                    crate::Backdrop::Peak { mut points, color, drift } => {
                        crate::render::drift_sky(&mut points, STATIC_SKY, self.parallax[0], self.parallax[1]);
                        crate::Backdrop::Peak { points, color, drift: [drift[0] + self.parallax[0], drift[1] + self.parallax[1]] }
                    }
                    body => body,
                })
            }
        }
        let mut drifted = SkyDrift {
            sink,
            parallax: self.sky_parallax(),
        };
        self.stage_scenery(&mut drifted, segment);
    }
    /// A slight camera pan toward the ship: the far backdrop drifts opposite
    /// to its sideways movement and dips as it climbs, nearer clouds more than
    /// the horizon. Title and map tours drift independently of the ship.
    #[inline(never)]
    pub fn sky_parallax(&self) -> [f32; 2] {
        if matches!(self.mode, Mode::Title | Mode::Attract) {
            // One horizontal cycle takes 512 beats (10.24 s); the smaller
            // vertical float takes 1024 beats (20.48 s).
            [self.wave(1) / 4.0, self.wave(2) / 32.0]
        } else {
            [self.view_x(), self.view_y() / 2.0]
        }
    }
    #[inline(never)]
    fn ship_exhaust(&self, ship: &Ship) -> u16 {
        let phase = if self.mode == Mode::Victory {
            (self.ticks - self.menu_ticks).rem_euclid(self.clock_period())
        } else {
            self.ticks
        } as u16;
        let length = 12 + (phase & 7);
        if ship.controls.flags & BOOST_ACTIVE != 0 {
            // Keep both faces of each flame; white flicker needs no extra faces.
            let color = if phase & 4 == 0 { 14 } else { 1 };
            (color << 8) | (length * 2)
        } else {
            (8 << 8) | length
        }
    }
    /// The ship's roll in radians, and whether it flashes white.
    #[inline(never)]
    fn ship_appearance(&self, ship: &Ship) -> (f32, bool) {
        // The barrel roll's linear spin rides on the coordinated bank, so the
        // end of the spin (a full turn) is continuous with the banked hull.
        // Negative angles lower the right wing (clockwise from the cockpit),
        // the bank's sense for a right turn, so a right roll spins negative.
        let spin = if ship.roll_ticks > 0.0 {
            (ROLL_TICKS - ship.roll_ticks) / ROLL_TICKS * crate::math::TURN * -f32::from(ship.roll_direction)
        } else {
            0.0
        };
        // 200 ms phases remain distinct at the current rendering cadence.
        let white = self.mode == Mode::Playing
            && (ship.hit_flash_ticks > 25.0
                || (ship.hit_flash_ticks > 5.0 && ship.hit_flash_ticks <= 15.0));
        (spin + ship.flight.bank, white)
    }
    /// The flight model's pitch (nose up while climbing) plus the authored
    /// ascent of the orbital bridge, in radians.
    #[inline(never)]
    fn ship_pitch(&self, ship: &Ship) -> f32 {
        let flight = ship.flight.pitch;
        if self.mode != Mode::Transition || self.stage_info.bridge_profile != 3 {
            return flight;
        }
        let tick = self.transition_ticks;
        // Up to twenty 256ths of a turn, nose up, through the ascent.
        let amount = if tick < 100.0 {
            tick / 5.0
        } else if tick < 300.0 {
            20.0
        } else {
            (400.0 - tick) / 5.0
        };
        flight - crate::math::turns256(amount)
    }
    #[cfg(test)]
    fn player_appearance(&self) -> (f32, bool) {
        self.ship_appearance(self.front())
    }
    #[cfg(test)]
    fn player_pitch(&self) -> f32 {
        self.ship_pitch(self.front())
    }
    #[cfg(test)]
    fn exhaust_appearance(&self) -> u16 {
        self.ship_exhaust(self.front())
    }
    #[cfg(test)]
    fn terrain(&self, sink: &mut impl GeometrySink, segment: &Segment<'_>) {
        crate::scenery::emit(
            sink,
            segment,
            self.stage_ticks,
            self.segment_index(),
            None,
            0.0,
            true,
        );
    }
}

#[inline(never)]
fn shadow_model(
    bank: &AssetBank<'_>,
    id: u8,
    position: Vec3,
    half: bool,
    camera_y: f32,
) -> crate::shadow::Caster {
    let spec = bank.shadow_spec(id);
    let scale = if half { 0.5 } else { 1.0 };
    crate::shadow::Caster {
        center: Vec3::new(
            position.x + f32::from(spec.offset_x) * scale,
            position.y - camera_y,
            position.z + f32::from(spec.offset_z) * scale,
        ),
        half_x: f32::from(spec.half_x) * scale,
        half_z: f32::from(spec.half_z) * scale,
        shape: spec.family | (spec.heading << 4),
    }
}

#[inline(never)]
fn placement_random(value: u8) -> u8 {
    (value >> 1) ^ if value & 1 != 0 { 0xb8 } else { 0 }
}

// Resident: used by projectile and bomb damage without duplicating the health
// comparison and timer update in the crowded SIM overlay.
#[inline(never)]
fn damage_boss_part(hp: &mut u8, damage: u8, flash: &mut f32) {
    let previous = *hp;
    *hp = hp.saturating_sub(damage);
    if *hp < previous && *flash <= 0.0 {
        *flash = ENEMY_HIT_FLASH_PENDING;
    }
}

#[inline(always)]
fn advance_enemy_hit_flash(flash: &mut f32, elapsed: f32) {
    *flash = if *flash == ENEMY_HIT_FLASH_PENDING {
        ENEMY_HIT_FLASH_TICKS * 2.0
    } else if *flash > ENEMY_HIT_FLASH_TICKS {
        (*flash - elapsed).max(ENEMY_HIT_FLASH_TICKS)
    } else {
        (*flash - elapsed).max(0.0)
    };
}

struct SceneBudget<'a, S: GeometrySink> {
    sink: &'a mut S,
    count: u16,
    limit: u16,
    camera_y: f32,
    color_override: u8,
    extra_flags: u8,
}
impl<S: GeometrySink> SceneBudget<'_, S> {
    #[inline(always)]
    fn begin_group(&self) -> (u16, Option<crate::render::Checkpoint>) {
        (self.count, self.sink.checkpoint())
    }

    #[inline(never)]
    fn finish_group(
        &mut self,
        (count, checkpoint): (u16, Option<crate::render::Checkpoint>),
    ) -> bool {
        if let Some(checkpoint) = checkpoint {
            if self.count > self.limit
                || self.sink.checkpoint().unwrap().dropped != checkpoint.dropped
            {
                self.sink.rollback(checkpoint);
                self.count = count;
                return false;
            }
        }
        true
    }
}
impl<S: GeometrySink> GeometrySink for SceneBudget<'_, S> {
    fn begin_mesh(&mut self) {
        self.sink.begin_mesh();
    }
    #[inline(never)]
    fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, color: u8, flags: u8) {
        let before = self.sink.checkpoint();
        if before.is_some() || self.count < self.limit {
            // Scenery (and so every STATIC_SKY face) is staged elsewhere; all
            // foreground geometry follows the chase camera.
            let camera_y = self.camera_y;
            self.sink.triangle(
                camera_point(a, camera_y),
                camera_point(b, camera_y),
                camera_point(c, camera_y),
                if self.color_override & 0x80 != 0 {
                    SECOND_SHIP_COLORS[color as usize & 15]
                } else if self.color_override != 0 {
                    self.color_override
                } else {
                    color
                },
                flags | self.extra_flags,
            );
            self.count += before.map_or(1, |before| {
                self.sink.checkpoint().unwrap().triangle_count - before.triangle_count
            });
        }
    }
}
#[inline(always)]
fn camera_point(p: Vec3, camera_y: f32) -> Vec3 {
    Vec3 {
        y: p.y - camera_y,
        ..p
    }
}
/// The chase camera's height: a quarter of the ship's in flight; menus
/// float around their authored framing.
#[inline(always)]
fn scene_camera_y(mode: Mode, player_y: f32, ticks: f32) -> f32 {
    if matches!(mode, Mode::Title | Mode::Attract) {
        let base = if mode == Mode::Title { 0.0 } else { 40.0 };
        base + crate::math::sin256(ticks / 4.0) / 64.0
    } else {
        40.0 + player_y / 4.0
    }
}
#[inline(always)]
fn actor_center_sim(actor: &Actor, bank: &AssetBank<'_>) -> Vec3 {
    Vec3 {
        x: actor.pos.x,
        y: actor_center_y(actor.kind, actor.pos.y, actor.flags, bank),
        z: actor.pos.z,
    }
}
#[inline(never)]
fn actor_center_y(kind: u8, y: f32, flags: u8, bank: &AssetBank<'_>) -> f32 {
    y + match kind {
        assets::ROCK => {
            if flags & assets::SMALL_DEBRIS != 0 {
                10.0
            } else {
                20.0
            }
        }
        assets::BUILDING => 30.0,
        _ => f32::from(bank.enemy(kind).center_y),
    }
}
#[inline(always)]
fn actor_center(actor: Actor, bank: &AssetBank<'_>) -> Vec3 {
    actor_center_sim(&actor, bank)
}
#[inline(always)]
fn close_xy(a: Vec3, b: Vec3, radius: f32) -> bool {
    (a.x - b.x).abs() <= radius && (a.y - b.y).abs() <= radius
}
/// Move `current` toward `target` by at most `pull`.
#[inline(always)]
fn magnet_coordinate(current: f32, target: f32, pull: f32) -> f32 {
    current + (target - current).clamp(-pull, pull)
}
/// An aimed shot's sideways speed, units a beat: it reaches the player's
/// lane as it closes `dz`.
#[inline(always)]
fn enemy_velocity(player: f32, origin: f32, dz: f32) -> f32 {
    ((player - origin).clamp(-512.0, 512.0) * 18.0 / dz).clamp(-8.0, 8.0)
}
/// The missile's guidance: the sideways speed that meets the target as the
/// missile closes `dz` at `closing` units a beat.
#[inline(always)]
fn missile_velocity(error: f32, closing: f32, dz: f32) -> f32 {
    (error.clamp(-512.0, 512.0) * closing / dz).clamp(-12.0, 12.0)
}
/// The ship has lives and is not waiting to return.
#[inline(always)]
fn ship_flying(ship: &Ship) -> bool {
    ship.lives != 0 && ship.respawn_ticks <= 0.0
}
/// The ship is flying within `radius` of `pos` in X and Y.
fn ship_near(ship: &Ship, pos: &Vec3, radius: f32) -> bool {
    ship_flying(ship) && close_xy(*pos, ship.player, radius)
}
// `each_ship` actions: each acts on the ship currently in front.
fn hit_ship(game: &mut Game) {
    if game.hit_dodge && game.roll_ticks > 0.0 {
        game.explode(game.hit_at, 3);
    } else {
        game.damage_player(game.hit_amount);
    }
}
fn collect_ship(game: &mut Game) {
    if game.hit_amount == 1 {
        game.shield = game.shield.saturating_add(60).min(100);
    } else {
        game.bombs = (game.bombs + 1).min(3);
    }
    game.score = game.score.saturating_add(50 / SCORE_UNIT as u16);
}
fn fly_ship(game: &mut Game) {
    if game.respawn_ticks > 0.0 {
        game.respawn_ticks = game.count_down(game.respawn_ticks);
        if game.respawn_ticks <= 0.0 {
            game.reset_ship();
        }
    } else if game.lives != 0 {
        // SAFETY: update_ships stored the caller's bank for this call.
        let bank = unsafe { &*(game.ship_bank as *const AssetBank<'_>) };
        game.update_player_controls(bank);
    }
    game.controls.clear_pending();
}
fn settle_ship(game: &mut Game) {
    game.controls.clear_pending();
}
/// A downed or retired co-op ship cannot light its afterburner.
fn boost_ship(game: &mut Game) {
    if ship_flying(game.front()) {
        game.tick_boost();
    } else {
        game.boost_cycle = 0.0;
        game.controls.flags &= !(BOOST_PENDING | BOOST_ACTIVE);
    }
}
fn reset_ship(game: &mut Game) {
    game.reset_ship();
}
/// The second player's ship colours: its blue trim (6, 14) turns red (2, 10).
pub(crate) const SECOND_SHIP_COLORS: [u8; 16] = [0, 1, 2, 3, 4, 5, 2, 7, 8, 9, 10, 11, 12, 13, 10, 15];
#[inline(never)]
fn tri(sink: &mut impl GeometrySink, a: Vec3, b: Vec3, c: Vec3, color: u8) {
    sink.triangle(a, b, c, color, 0);
}
// Each byte selects x from its low two bits and y from its next two bits.
// Keep the original face order: equal-depth sorting preserves the shield rim
// before its inset, and partial scene budgets retain the same triangle prefix.
static DIAMOND_FACES: [[u8; 3]; 2] = [[4, 9, 6], [4, 6, 1]];
static SHIELD_FACES: [[u8; 3]; 3] = [[8, 10, 6], [8, 6, 4], [4, 6, 1]];
// The bomb pickup is the HUD's bomb icon: a solid rectangle split along one
// diagonal, wound like the diamond.
static BOMB_FACES: [[u8; 3]; 2] = [[8, 10, 2], [8, 2, 0]];

#[inline(never)]
fn flat_shape(
    sink: &mut impl GeometrySink,
    p: Vec3,
    rx: f32,
    ry: f32,
    mut colors: u8,
    faces: &[[u8; 3]],
) {
    // Alternate the packed palette nibbles between facets. Uniform shapes
    // repeat their color in both nibbles; actor proxies retain two hull shades.
    // The spare center entry makes every masked selector a valid array index.
    let x = [p.x - rx, p.x, p.x + rx, p.x];
    let y = [p.y - ry, p.y, p.y + ry, p.y];
    for face in faces {
        let mut points = [p; 3];
        for corner in 0..3 {
            let selector = face[corner];
            points[corner].x = x[(selector & 3) as usize];
            points[corner].y = y[((selector >> 2) & 3) as usize];
        }
        tri(sink, points[0], points[1], points[2], colors & 15);
        colors = colors.rotate_right(4);
    }
}

#[inline(never)]
fn diamond(sink: &mut impl GeometrySink, p: Vec3, r: f32, color: u8) {
    flat_shape(sink, p, r, r, color | color << 4, &DIAMOND_FACES);
}

#[inline(never)]
fn cave_flyer_proxy(sink: &mut impl GeometrySink, bank: &AssetBank<'_>, kind: u8, p: Vec3) {
    // Both cave flyers store left wing, right wing, crown and keel at 1..=4.
    // Flatten their front silhouette to two facets, retaining the skimmer's
    // broad cyan wings and the Needle's narrower purple hull. Read the baked
    // model so its scale and palette remain consistent at the LOD boundary.
    // Two triangles also fit the per-actor reservation during budget fallback.
    let mut points = [p; 4];
    for (index, point) in points.iter_mut().enumerate() {
        let vertex = bank.vertex(kind, index as u8 + 1);
        point.x += vertex.x;
        point.y += vertex.y;
    }
    tri(sink, points[0], points[2], points[3], bank.face(kind, 0).1);
    tri(sink, points[3], points[2], points[1], bank.face(kind, 2).1);
}

#[inline(never)]
fn actor_proxy(
    sink: &mut impl GeometrySink,
    bank: &AssetBank<'_>,
    kind: u8,
    p: Vec3,
    radius: f32,
) {
    // Most models lead with their broad front facets. These three families
    // instead lead with accent panels; use their visible hull colors so the
    // distance and budget proxies retain the detailed model's appearance.
    // Low nibble selects the first facet; every second index is nonzero.
    // One bounded color lookup loop keeps the native combat overlay compact.
    let mut faces = match (bank.level(), kind) {
        (2 | 3, assets::DIVER) => 0x24,
        (10 | 11, assets::FIGHTER) => 0x19,
        (14, assets::DIVER) => 0x23,
        _ => 0x10,
    };
    let mut colors = 0u8;
    while faces != 0 {
        colors = colors.rotate_right(4) | bank.face(kind, faces & 15).1 << 4;
        faces >>= 4;
    }
    flat_shape(sink, p, radius, radius, colors, &DIAMOND_FACES);
}

#[inline(never)]
fn shield_pickup(sink: &mut impl GeometrySink, p: Vec3) {
    // Paint the pale rim before the green inset. Equal depths retain this
    // order, keeping the camera-facing shield to six triangles in total.
    // Use green for subpixel rims: a distant gray edge can otherwise
    // displace the green face when terrain competes for cell colors.
    let rim = if p.z > 600.0 { 5 } else { 15 };
    flat_shape(sink, p, 13.0, 13.0, rim | rim << 4, &SHIELD_FACES);
    flat_shape(sink, p, 10.0, 10.0, 0x55, &SHIELD_FACES);
}

/// The HUD's bomb icon as a camera-facing 4:3 rectangle with the shield
/// pickup's pale rim: rim first, then the purple inset at equal depth.
#[inline(never)]
fn bomb_pickup(sink: &mut impl GeometrySink, p: Vec3) {
    // Keep at least one projected pixel of pale rim on purple skies. The
    // projection scales are 80 horizontally and 133 vertically; the margins
    // grow with depth and keep three units on nearby pickups.
    let margin_x = (p.z / 64.0 + 1.0).max(3.0);
    let margin_y = (p.z / 128.0 + 1.0).max(3.0);
    flat_shape(sink, p, 13.0 + margin_x, 9.0 + margin_y, 0xff, &BOMB_FACES);
    flat_shape(sink, p, 13.0, 9.0, 0x44, &BOMB_FACES);
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod story_tests;

#[cfg(test)]
mod balance_tests;

#[cfg(test)]
mod boost_tests;

#[cfg(all(test, feature = "host-tools"))]
mod rate_tests;

#[cfg(test)]
mod coop_tests;

#[cfg(test)]
mod damage_flash_tests;

#[cfg(test)]
mod culling_budget_tests;

#[cfg(all(test, feature = "host-tools"))]
mod lod_tests;

#[cfg(all(test, feature = "host-tools"))]
mod shadow_tests;

#[cfg(all(test, feature = "host-tools"))]
mod camera_clearance_tests;

#[cfg(all(test, feature = "host-tools"))]
mod flyby_capture_tests;

#[cfg(all(test, feature = "host-tools"))]
mod boss_render_tests;

#[cfg(all(test, feature = "host-tools"))]
mod boss_tests;
