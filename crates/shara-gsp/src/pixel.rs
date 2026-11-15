//! How a drawn pixel meets the frame (docs/a2410.md "The pixel pipeline"): the source is a palette entry,
//! entry 0 is the key colour when transparency is on, and the pixel either replaces the frame's colour or
//! blends over it in RGB.

/// The pixel operation of a drawing command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Ppop {
    /// The source's palette colour replaces the frame's.
    Replace = 0,
    /// The source's palette colour over the frame's at the drawing environment's alpha, scaled by the
    /// command's alpha map: each channel `mix(source, frame, alpha)`.
    Blend = 1,
}

/// The alpha a Blend command applies at one pixel: the drawing environment's `alpha` scaled by the
/// command's alpha map (255 where it has none), rounded: `(alpha * map + 127) / 255`.
#[inline(always)]
pub const fn effective_alpha(alpha: u8, map: u8) -> u8 { ((alpha as u32 * map as u32 + 127) / 255) as u8 }

/// One channel of a blend: `s` over `d` at `a` (0 is all destination, 255 all source), rounded. The GPU
/// blends in eight-bit fixed point of its own, so its result may differ from this by one step.
#[inline(always)]
pub const fn mix(s: u8, d: u8, a: u8) -> u8 { ((s as u32 * a as u32 + d as u32 * (255 - a as u32) + 127) / 255) as u8 }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alpha_scales_by_the_map_and_mixes_channels() {
        assert_eq!((effective_alpha(255, 255), effective_alpha(255, 0), effective_alpha(0, 255)), (255, 0, 0));
        assert_eq!((effective_alpha(200, 128), effective_alpha(128, 128)), (100, 64));
        assert_eq!((mix(200, 100, 255), mix(200, 100, 0), mix(200, 100, 128)), (200, 100, 150));
        assert_eq!(mix(0, 255, 64), 191, "black at a quarter over white");
    }
}
