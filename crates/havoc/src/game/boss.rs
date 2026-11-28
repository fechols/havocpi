//! Boss instances and the Gate Guardian's synchronized splitting waves.
use super::*;

/// Beats a splitting wave takes to fly apart.
const BOSS_SPLIT_TICKS: f32 = 50.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct BossInstance {
    pub(super) pos: Vec3,
    pub(super) left: u8,
    pub(super) right: u8,
    pub(super) core: u8,
    /// Hit feedback, as `Game::actor_hit_flash_ticks`.
    pub(super) flash: f32,
}

impl BossInstance {
    pub(super) const EMPTY: Self = Self {
        pos: Vec3::ZERO,
        left: 0, right: 0, core: 0, flash: 0.0,
    };
    pub(super) const ORIGINAL: Self = Self {
        pos: Vec3::new(0.0, 0.0, 1800.0),
        left: BOSS_SIDE_HP, right: BOSS_SIDE_HP, core: BOSS_CORE_HP, flash: 0.0,
    };

    #[inline(always)]
    pub(super) fn exposed(&self) -> bool { self.left == 0 && self.right == 0 }

    /// A turret (0 left, 1 right) or the core (2) of a boss drawn at
    /// `1 / divisor` of its size.
    #[inline(never)]
    pub(super) fn part_position(&self, part: u8, divisor: f32) -> Vec3 {
        let side = part < 2;
        let x = BOSS_TURRET_X / divisor;
        let y = if side { BOSS_TURRET_Y / divisor } else { 0.0 };
        let z = -(if side { BOSS_TURRET_Z } else { BOSS_CORE_Z }) / divisor;
        Vec3::new(self.pos.x + if part == 0 { -x } else if part == 1 { x } else { 0.0 },
                  self.pos.y + y, self.pos.z - z)
    }

}

pub(super) const INITIAL_BOSSES: [BossInstance; 4] = [
    BossInstance::ORIGINAL, BossInstance::EMPTY, BossInstance::EMPTY, BossInstance::EMPTY,
];

impl Game {
    #[inline(always)]
    pub(super) fn boss_count(&self) -> usize { 1 << self.boss_phase }

    #[inline(always)]
    pub(super) fn boss_scale_shift(&self) -> u8 {
        if self.boss_phase == 0 { 0 } else { self.boss_phase + 1 }
    }

    #[inline(always)]
    pub(super) fn boss_divisor(&self) -> f32 { (1u32 << self.boss_scale_shift()) as f32 }

    #[inline(never)]
    pub(super) fn reset_bosses(&mut self) {
        self.bosses = INITIAL_BOSSES;
        self.boss_phase = 0;
        self.boss_split_ticks = 0.0;
    }

    #[inline(never)]
    pub(super) fn boss_health(&self) -> u8 {
        if !self.boss_started || self.boss_defeated { return 0; }
        let mut hp = 0u16;
        for boss in &self.bosses[..self.boss_count()] {
            if boss.core > 0 {
                hp += u16::from(boss.left) + u16::from(boss.right) + u16::from(boss.core);
            }
        }
        ((hp + 1) >> 1).min(100) as u8
    }

    #[inline(never)]
    pub(super) fn split_destination(phase: u8, slot: usize) -> Vec3 {
        Vec3::new(
            if slot & 1 == 0 { -1.0 } else { 1.0 } * if phase == 1 { 74.0 } else { 55.0 },
            if phase == 1 { 0.0 } else if slot < 2 { -40.0 } else { 40.0 },
            500.0,
        )
    }

    #[inline(never)]
    pub(super) fn advance_boss_split(&mut self) {
        // The remaining distance is shared evenly over the beats left, and
        // the last tick lands on the target.
        let left = self.boss_split_ticks;
        let share = (self.dt / left).min(1.0);
        for i in 0..self.boss_count() {
            let target = Self::split_destination(self.boss_phase, i);
            let pos = &mut self.bosses[i].pos;
            *pos = if share >= 1.0 { target } else { *pos + (target - *pos) * share };
        }
        self.boss_split_ticks = self.count_down(left);
        if self.boss_split_ticks <= 0.0 {
            for i in 0..self.boss_count() {
                self.bosses[i].pos = Self::split_destination(self.boss_phase, i);
            }
        }
    }

    #[inline(never)]
    pub(super) fn begin_boss_split(&mut self) {
        let parents = [self.bosses[0].pos, self.bosses[1].pos];
        self.boss_phase += 1;
        self.boss_split_ticks = BOSS_SPLIT_TICKS;
        self.refill_ships();
        self.shots = [Shot::EMPTY; SHOTS];
        self.missile_targets = [0; SHOTS];
        self.actors = [Actor::EMPTY; ACTORS];
        self.actor_hit_flash_ticks = [0.0; ACTORS];
        self.explosions = [Explosion::EMPTY; 6];
        for i in 0..self.boss_count() {
            let pos = parents[if self.boss_phase == 1 { 0 } else { i & 1 }];
            self.bosses[i] = BossInstance {
                pos, left: BOSS_SIDE_HP >> self.boss_phase,
                right: BOSS_SIDE_HP >> self.boss_phase,
                core: BOSS_CORE_HP >> self.boss_phase, flash: 0.0,
            };
        }
        self.sound(Effect::BossExplosion, 0);
    }

    /// Consume at most one boss part per projectile, with protected cores
    /// absorbing shots. Wave changes are deferred until the whole damage pass.
    #[inline(never)]
    pub(super) fn hit_boss(&mut self, old_z: f32, shot: &Shot) -> Option<Effect> {
        if !self.boss_started || self.boss_defeated || self.boss_split_ticks > 0.0 { return None; }
        let divisor = self.boss_divisor();
        let depth = BOSS_HIT_DEPTH / divisor;
        for i in 0..self.boss_count() {
            let boss = &mut self.bosses[i];
            if boss.core == 0 { continue; }
            // Side bounds are disjoint: use position relative to this boss.
            let side = u8::from(shot.pos.x >= boss.pos.x);
            for part in [side, 2] {
                if (part == 0 && boss.left == 0) || (part == 1 && boss.right == 0) { continue; }
                let target = boss.part_position(part, divisor);
                let radius = (if part == 2 { BOSS_CORE_RADIUS } else { BOSS_TURRET_RADIUS }) / divisor;
                if !swept_z(old_z, shot.pos.z, target.z, depth)
                    || !close_xy(shot.pos, target, radius) { continue; }
                let open = boss.exposed();
                let hp = match part { 0 => &mut boss.left, 1 => &mut boss.right, _ => &mut boss.core };
                if part != 2 || open { damage_boss_part(hp, shot.damage, &mut boss.flash); }
                return Some(if *hp == 0 {
                    if part == 2 { Effect::BossExplosion } else { Effect::EnemyExplosion }
                } else if shot.kind == 3 { Effect::MissileImpact } else { Effect::BossHit });
            }
        }
        None
    }

    #[inline(never)]
    pub(super) fn check_boss_death(&mut self) {
        if self.boss_defeated || self.boss_split_ticks > 0.0
            || self.bosses[..self.boss_count()].iter().any(|boss| boss.core != 0) { return; }
        if self.stage_info.boss_kind == 5 && self.boss_phase < 2 {
            self.begin_boss_split();
            return;
        }
        self.boss_defeated = true;
        self.refill_ships();
        self.score = self.score.saturating_add(5000 / super::SCORE_UNIT as u16);
        self.sound(Effect::BossExplosion, 0);
        for x in [-80.0, -40.0, 0.0, 40.0, 80.0] {
            self.explode(Vec3::new(x, 0.0, self.bosses[0].pos.z), 7);
        }
        self.clear_hostile_shots();
    }
}
