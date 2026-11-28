//! Small collision helpers.

/// The swept segment from `from` to `to` overlaps the interval within
/// `radius` of `target` (all inclusive).
#[inline(always)]
pub(super) fn swept_z(from: f32, to: f32, target: f32, radius: f32) -> bool {
    from.min(to) <= target + radius && from.max(to) >= target - radius
}
