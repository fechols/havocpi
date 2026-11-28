//! The medal reveal after the final victory.
use crate::{
    assets::{AssetBank, MEDAL},
    emit_mesh, math, GeometrySink, Vec3,
};

/// Beats the medal takes to arrive, and the battlefield to fade before it.
pub const REVEAL_TICKS: f32 = 400.0;
pub const FADE_TICKS: f32 = 100.0;

// Five descending VIC-II luminance steps; the final step is complete black.
// Keep this beside victory code so ordinary gameplay pays no resident cost.
static FADE: [[u8; 16]; 5] = [
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    [0, 15, 2, 14, 9, 9, 6, 8, 9, 11, 8, 11, 11, 5, 6, 12],
    [0, 12, 0, 9, 11, 11, 0, 9, 11, 0, 9, 0, 0, 9, 0, 11],
    [0, 11, 0, 11, 0, 0, 0, 11, 0, 0, 11, 0, 0, 11, 0, 0],
    [0, 11, 0, 0, 0, 0, 0, 11, 0, 0, 0, 0, 0, 0, 0, 0],
];

#[inline(never)]
pub fn fade_color(color: u8, ticks: f32) -> u8 {
    if ticks >= FADE_TICKS {
        0
    } else {
        FADE[(ticks.max(0.0) / 20.0) as usize][(color & 15) as usize]
    }
}

/// Move a real mesh toward the camera, retaining a safe depth at full size.
/// Angles are authored in 256ths of a turn.
#[inline(never)]
pub fn emit(sink: &mut impl GeometrySink, bank: &AssetBank<'_>, ticks: f32, animation: f32) {
    let remaining = (REVEAL_TICKS - ticks.min(REVEAL_TICKS)) / REVEAL_TICKS;
    let eased = remaining * remaining;
    let depth = 102.0 + 922.0 * eased;
    let idle = ticks >= REVEAL_TICKS;
    let phase = math::turns256(animation / 4.0);
    let sway = |angle: f32| if idle { 2.0 * angle.sin() } else { 0.0 };
    let yaw = 6.0 + 34.0 * eased + sway(phase);
    let pitch = 4.0 + 8.0 * eased + sway(phase + math::TURN / 4.0);
    let roll = -10.0 * eased;
    emit_mesh(
        sink,
        bank,
        MEDAL,
        Vec3::new(0.0, 0.0, depth),
        math::turns256(yaw),
        math::turns256(pitch),
        math::turns256(roll),
        false,
    );
}
