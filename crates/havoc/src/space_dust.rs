//! Harmless, one-pixel forward-motion cues behind space-scene geometry.

use crate::game::Mode;

pub const SPECK_COUNT: usize = 8;
pub const COLOR: u8 = 11;

/// Prepared once per frame: positions in the C64's 160 x 200 picture.
/// Offscreen positions have y=255, outside all bands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpaceDustFrame {
    positions: [(f32, f32); SPECK_COUNT],
}

impl SpaceDustFrame {
    pub const EMPTY: Self = Self {
        positions: [(0.0, 255.0); SPECK_COUNT],
    };

    /// `ticks` is the travel clock in beats (`Game::travel_time`); it
    /// continues across crossings and wraps naturally. These particles are
    /// screen-space background ink, never game actors.
    #[inline(never)]
    pub fn prepare(&mut self, stage: u8, mode: Mode, ticks: f32) -> Option<&Self> {
        if !(12..18).contains(&stage)
            || !matches!(
                mode,
                Mode::Playing | Mode::Transition | Mode::Attract | Mode::Respawning
            )
        {
            return None;
        }
        let mut salt = 0xa7u8;
        for index in 0..SPECK_COUNT {
            // Each speck flies out over 256 beats, 32 beats behind the last.
            let shifted = (ticks + 32.0 * index as f32).rem_euclid(65536.0);
            let phase = shifted % 256.0;
            // Derive a new heading only when this speck respawns.
            let mut ray = ((shifted / 256.0) as u8).wrapping_add(salt);
            ray ^= ray << 3;
            ray ^= ray >> 5;
            ray ^= ray << 1;
            // A quadratic radius accelerates outward without growing the dot.
            let radius = phase * phase / 512.0;
            // Quarter, half and three-quarter slopes in eight octants give
            // 24 outward headings.
            let minor = if ray & 8 == 0 { radius / 4.0 } else { radius / 2.0 };
            let minor = if ray & 16 == 0 { minor } else { radius - minor };
            let (dx, dy) = if ray & 1 == 0 { (radius, minor) } else { (minor, radius) };
            let x = if ray & 2 == 0 { 80.0 + dx } else { 80.0 - dx };
            let y = if ray & 4 == 0 { 100.0 + dy } else { 100.0 - dy };
            let visible = (0.0..160.0).contains(&x) && (0.0..200.0).contains(&y);
            self.positions[index] = (x, if visible { y } else { 255.0 });
            salt = salt.wrapping_add(29);
        }
        Some(self)
    }

    #[inline(always)]
    pub fn positions(&self) -> &[(f32, f32); SPECK_COUNT] {
        &self.positions
    }

    /// Called after clearing, before triangles, so even black geometry occludes.
    #[inline(never)]
    pub(crate) fn draw_band(&self, band: u8, canvas: &mut impl crate::render::Canvas) {
        for &(x, y) in &self.positions {
            if y < 200.0 && (y as u8) >> 3 == band {
                // Only prepare() can create positions. A matching valid band
                // proves y<200 and x<160; one plot is exactly one logical pixel.
                canvas.plot((y as u8 & 7) as usize, x as usize, COLOR);
            }
        }
    }
}

