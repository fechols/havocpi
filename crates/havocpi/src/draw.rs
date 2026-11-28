//! A game frame for the presenter (`shara_crt::Frame`): the 3D world the game emits (`world::WorldSink`)
//! and, as 2D quads, everything the C64 put on top: the bitmap-painted captions (`havoc::hud`), the
//! cockpit readouts that were sprites (`havoc::hud_sprites`), the reticle, the space dust, the hit
//! vignette and the bomb's shake.
//!
//! The picture is 360 lines of square pixels, as wide as the window is in proportion (`picture_for`:
//! 480 across at 4:3, 640 at 16:9), and fills the tube: there is no border. The world keeps the C64
//! picture's view from top to bottom, and a wider picture shows more of it to the sides. The captions
//! keep their 160 x 200 layout, each of its pixels three across and two down, in the middle of the
//! picture; the cockpit readouts sit in the picture's corners. What the C64's border flashed (a hit, a
//! bomb) is a vignette mixed over the world, which also glows while the shield is low. Every model is
//! drawn in full at any distance (`havoc::detail`).
use std::sync::Arc;

use havoc::assets::{AssetBank, Segment};
use havoc::game::{Game, Mode as GameMode};
use havoc::hud_sprites::{self, DisplayState};
use havoc::projection::{self, Viewport};
use havoc::render::{Canvas, PALETTE_RGB};
use havoc::space_dust::{self, SpaceDustFrame};
use shara_crt::{Frame, Image, Picture, Quad};

use crate::world::WorldSink;

const SPLASH: &[u8; 10_001] = include_bytes!("../../../assets/splash/havoc_splash.bin");
/// The C64's picture, which the captions are laid out in and the splash screen is.
const C64_WIDTH: u32 = havoc::render::WIDTH as u32;
const C64_HEIGHT: u32 = havoc::render::HEIGHT as u32;
/// The picture's lines, its widths (4:3 to 12:5, in steps) and its rate.
const LINES: u32 = 360;
const WIDTHS: (u32, u32, u32) = (480, 864, 8);
const REFRESH_MHZ: u32 = 60_000;
/// The pixels a unit of x/z and of y/z cover. Down the picture it is the C64's 133 of its 200 rows, on
/// 360. Across it is the C64's 80 wide pixels as its monitor showed them (each 1.89 lines wide: 384 scan
/// pixels across a 4:3 picture of 272 lines), so shapes keep their proportions.
const VIEW_SCALE: (f32, f32) = (272.0, 133.0 * LINES as f32 / 200.0);
/// A caption pixel, in the picture's.
const CAPTION_PIXEL: (i32, i32) = (3, 2);
/// The monitor's bezel hides the picture's outermost pixels (its raster is overscanned): the captions
/// and the readouts keep this far from the top and bottom, and the readouts from the sides.
const SAFE: (i32, i32) = (20, 8);
/// How far a caption's full-width strip is drawn past the picture's edge, so the shake uncovers none.
const BLEED: i32 = 16;
/// The caption rows left out (nothing is drawn in them), by the game's mode: 28 of the 200, so the
/// rest fit 344 lines two apiece. The title's and the results' screens have their middle clear, the
/// game's the rows above and below its panels.
const TITLE_CUTS: [(i32, i32); 2] = [(69, 83), (115, 129)];
const GAME_CUTS: [(i32, i32); 2] = [(53, 67), (140, 154)];
/// The cockpit readouts: a sprite's 24 x 21 pixels, and how far the C64 kept them from the top band and
/// from the picture's bottom (caption rows).
const READOUT_SIZE: (i32, i32) = (24, 21);
const READOUT_TOP: i32 = 12;
const READOUT_BOTTOM: i32 = 175;
/// The C64's shared sprite colours: the gauges' grey and the text's white.
const SPRITE_GREY: u8 = 12;
const SPRITE_WHITE: u8 = 1;
/// The vignette at its strongest (a hit, a bomb), and how fast it fades once the flash is over.
const FLASH_ALPHA: f32 = 230.0;
const FLASH_FADE_MS: f32 = 140.0;
/// The shield (of 100) at and under which the vignette glows red, and that glow's alpha (it pulses
/// between the two about once a second).
const LOW_SHIELD: u8 = 25;
const LOW_ALPHA: (f32, f32) = (50.0, 110.0);
const RED: u8 = 2;
/// The reticle: the C64's white, two pixels square.
const RETICLE: u8 = 1;

/// What the platform adds to a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    pub paused: bool,
    /// Frames per second in tenths, when the readout is on.
    pub fps_tenths: Option<u16>,
    /// The blink clock: the C64 counted its drawn frames, about nine a second.
    pub serial: u16,
    /// `BombEffect::sample`: the fine scroll (x in bits 0-2 in hires pixels, y in bits 3-5, 3 at rest)
    /// and the colour the C64's border flashed (0: none), which the vignette takes.
    pub shake: [u8; 2],
    /// The platform's clock, milliseconds: the vignette fades and pulses by it.
    pub time_ms: u32,
}

/// What a frame held (telemetry).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Drawn {
    /// Faces drawn.
    pub triangles: u16,
    /// Faces that only cast shadows (they face away from the camera).
    pub cast: u16,
}

/// A palette entry as the picture's colour, opaque.
fn colour(index: u8) -> [u8; 4] {
    let [r, g, b] = PALETTE_RGB[(index & 15) as usize];
    [r, g, b, 255]
}

/// The picture for a window `pixel_w` x `pixel_h`: 360 lines, as wide as the window's shape (rounded to a
/// step, 4:3 to 12:5).
pub fn picture_for(pixel_w: u32, pixel_h: u32) -> Picture {
    let (lo, hi, step) = WIDTHS;
    let h = pixel_h.max(1) as u64;
    let w = (LINES as u64 * pixel_w as u64 * 2 + h * step as u64) / (2 * h * step as u64) * step as u64;
    Picture { width: (w as u32).clamp(lo, hi), height: LINES, refresh_mhz: REFRESH_MHZ }
}

pub struct Painter {
    picture: Picture,
    /// The 3D world's faces, collected anew each frame.
    world: WorldSink,
    dust: SpaceDustFrame,
    splash: Arc<Image>,
    /// The vignette's alpha map for each picture width used so far.
    vignettes: Vec<(u32, Arc<Image>)>,
    /// The flash: its colour, its level (1 while the C64's border would be lit, fading after) and the
    /// clock it was last advanced at.
    flash: (u8, f32, u32),
}

/// The splash screen's 160 x 200 colour indices from the C64's bitmap format: 8000 bytes of bitmap
/// (two bits a pixel, cell by cell), 1000 of screen RAM, 1000 of colour RAM and the background colour.
pub fn splash_pixels(image: &[u8; 10_001]) -> Vec<u8> {
    let mut pixels = vec![0u8; (C64_WIDTH * C64_HEIGHT) as usize];
    for cell in 0..1000 {
        let (cx, cy) = (cell % 40, cell / 40);
        let colours = [image[10_000] & 15, image[8000 + cell] >> 4, image[8000 + cell] & 15, image[9000 + cell] & 15];
        for row in 0..8 {
            let bits = image[cell * 8 + row];
            for column in 0..4 {
                pixels[(cy * 8 + row) * C64_WIDTH as usize + cx * 4 + column] = colours[(bits >> (6 - column * 2) & 3) as usize];
            }
        }
    }
    pixels
}

/// The vignette's alpha over a picture `width` x `height`: none in the middle, rising to full in the
/// corners (three quarters of it halfway along an edge).
pub fn vignette_alpha(width: u32, height: u32) -> Vec<u8> {
    let mut alpha = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        let ny = (y as f32 + 0.5) / height as f32 * 2.0 - 1.0;
        for x in 0..width {
            let nx = (x as f32 + 0.5) / width as f32 * 2.0 - 1.0;
            let d = ((nx * nx + ny * ny) * 0.5).sqrt();
            let t = ((d - 0.28) / 0.62).clamp(0.0, 1.0);
            alpha.push((t * t * (3.0 - 2.0 * t) * 255.0).round() as u8);
        }
    }
    alpha
}

/// The view of the world a picture `width` pixels across has.
pub fn viewport(width: u32) -> Viewport {
    let (width, height) = (width as f32, LINES as f32);
    Viewport { width, height, centre: (width / 2.0, height / 2.0), scale: VIEW_SCALE }
}

/// Where the captions' 160 x 200 layout lies in a picture `width` pixels across.
#[derive(Clone, Copy)]
struct Captions {
    /// The picture's width and the layout's left edge in it.
    width: i32,
    left: i32,
    cuts: [(i32, i32); 2],
}

impl Captions {
    fn new(width: u32, mode: GameMode) -> Captions {
        let cuts = if matches!(mode, GameMode::Title | GameMode::Attract | GameMode::Victory) { TITLE_CUTS } else { GAME_CUTS };
        Captions { width: width as i32, left: (width as i32 - C64_WIDTH as i32 * CAPTION_PIXEL.0) / 2, cuts }
    }

    /// The picture's lines a caption row covers: its first and how many (`None`: a row left out). The
    /// first and last rows reach the picture's edge and past it.
    fn lines(&self, row: i32) -> Option<(i32, i32)> {
        let mut out = 0;
        for &(first, end) in &self.cuts {
            if row >= end {
                out += end - first;
            } else if row >= first {
                return None;
            }
        }
        let top = SAFE.1 + CAPTION_PIXEL.1 * (row - out);
        Some(match row {
            0 => (-BLEED, top + CAPTION_PIXEL.1 + BLEED),
            r if r == C64_HEIGHT as i32 - 1 => (top, CAPTION_PIXEL.1 + SAFE.1 + BLEED),
            _ => (top, CAPTION_PIXEL.1),
        })
    }

    /// The picture's pixels the caption pixels `first..end` of a row cover: the first and how many. A
    /// strip (`reach`) that starts or ends at the layout's edge goes on to the picture's and past it.
    fn across(&self, first: i32, end: i32, reach: bool) -> (i32, i32) {
        let x0 = if reach && first == 0 { -BLEED } else { self.left + CAPTION_PIXEL.0 * first };
        let x1 = if reach && end == C64_WIDTH as i32 { self.width + BLEED } else { self.left + CAPTION_PIXEL.0 * end };
        (x0, x1 - x0)
    }
}

impl Painter {
    /// A painter for a window `pixel_w` x `pixel_h`.
    pub fn new(pixel_w: u32, pixel_h: u32) -> Painter {
        let rgba: Vec<u8> = splash_pixels(SPLASH).iter().flat_map(|&p| colour(p)).collect();
        let splash = Image::new(C64_WIDTH, C64_HEIGHT, rgba);
        Painter { picture: picture_for(pixel_w, pixel_h), world: WorldSink::new(), dust: SpaceDustFrame::EMPTY, splash, vignettes: Vec::new(), flash: (0, 0.0, 0) }
    }

    /// The window's new size: the picture takes its shape with the next frame.
    pub fn set_window(&mut self, pixel_w: u32, pixel_h: u32) { self.picture = picture_for(pixel_w, pixel_h); }

    /// The picture's width in pixels.
    pub fn width(&self) -> u32 { self.picture.width }

    /// The splash screen, as the C64 shows it while the game loads: its picture over the middle of ours.
    pub fn splash(&mut self) -> Frame {
        let mut frame = Frame::new(self.picture, [0; 3]);
        let wide = (C64_WIDTH * CAPTION_PIXEL.0 as u32) as f32;
        let left = (self.width() as f32 - wide) / 2.0;
        frame.over.push(Quad::image([left, 0.0, wide, LINES as f32], &self.splash, [255; 4]));
        frame
    }

    /// The vignette's alpha map for the picture's width (white, its alpha the map), made the first time
    /// the width is used.
    fn vignette(&mut self) -> Arc<Image> {
        let width = self.width();
        if let Some((_, map)) = self.vignettes.iter().find(|(w, _)| *w == width) {
            return map.clone();
        }
        let rgba: Vec<u8> = vignette_alpha(width, LINES).iter().flat_map(|&a| [255, 255, 255, a]).collect();
        let map = Image::new(width, LINES, rgba);
        self.vignettes.push((width, map.clone()));
        map
    }

    /// The vignette's colour and alpha this frame: the flash (the colour the C64's border took, then its
    /// fade), or the low shield's red glow where that is the stronger.
    fn vignette_now(&mut self, border: u8, shield_low: bool, time_ms: u32) -> Option<(u8, u8)> {
        let (colour, level, last) = &mut self.flash;
        let dt = time_ms.wrapping_sub(*last).min(1000) as f32;
        *last = time_ms;
        if border & 15 != 0 {
            (*colour, *level) = (border & 15, 1.0);
        } else {
            *level *= (-dt / FLASH_FADE_MS).exp();
            if *level < 0.01 {
                *level = 0.0;
            }
        }
        let flash = *level * FLASH_ALPHA;
        let wave = 0.5 - 0.5 * ((time_ms % 1000) as f32 * (std::f32::consts::TAU / 1000.0)).cos();
        let low = if shield_low { LOW_ALPHA.0 + (LOW_ALPHA.1 - LOW_ALPHA.0) * wave } else { 0.0 };
        let (colour, alpha) = if flash >= low { (*colour, flash) } else { (RED, low) };
        (alpha >= 1.0).then_some((colour, alpha.min(255.0) as u8))
    }

    /// Draws the game as it stands. Call `Game::prepare_damage_feedback_frame` first, once per frame.
    pub fn frame(&mut self, game: &mut Game, bank: &AssetBank<'_>, segment: &Segment<'_>, o: &Options) -> (Frame, Drawn) {
        let width = self.width();
        let view = viewport(width);
        projection::set_viewport(Some(view));
        // Every model in full at any distance: the C64's levels of detail are not needed here.
        havoc::detail::set_full(true);
        let status = game.hud();
        let mut frame = Frame::new(self.picture, PALETTE_RGB[(game.sky_color() & 15) as usize]);

        // The shake: the C64's fine scroll, a hires pixel of it a pixel and a half here and a row two.
        let [scroll, border] = o.shake;
        let shift = (((scroll & 7) as i32 * CAPTION_PIXEL.0 / 2) as f32, ((((scroll >> 3) & 7) as i32 - 3) * CAPTION_PIXEL.1) as f32);

        // The space dust, under the world: every face hides it.
        if let Some(dust) = self.dust.prepare(status.section, status.mode, game.travel_time()) {
            for &(x, y) in dust.positions() {
                if y < C64_HEIGHT as f32 {
                    let at = ((x * width as f32 / C64_WIDTH as f32).floor(), (y * LINES as f32 / C64_HEIGHT as f32).floor());
                    frame.under.push(Quad::fill([at.0 + shift.0, at.1 + shift.1, 2.0, 2.0], colour(space_dust::COLOR)));
                }
            }
        }

        // The world: every face the game emits, with depth and shadows.
        game.render(&mut self.world, bank, segment);
        let (faces, cast) = self.world.counts();
        let mut world = self.world.take(&view);
        world.view.centre[0] += shift.0;
        world.view.centre[1] += shift.1;
        frame.world = Some(world);
        let drawn = Drawn { triangles: faces.min(u16::MAX as usize) as u16, cast: cast.min(u16::MAX as usize) as u16 };
        // The reticle hides behind the player's own hull.
        let aim = game.reticle_position().filter(|&(x, y)| !o.paused && !self.world.covers(&view, x, y));

        // The vignette, over the world and under the captions; it does not shake.
        let shield_low = status.mode == GameMode::Playing && status.shield <= LOW_SHIELD;
        if let Some((tint, alpha)) = self.vignette_now(border, shield_low, o.time_ms) {
            let map = self.vignette();
            let [r, g, b, _] = colour(tint);
            frame.over.push(Quad::image([0.0, 0.0, width as f32, LINES as f32], &map, [r, g, b, alpha]));
        }

        // The captions the C64 painted into its bitmap, band by band.
        let captions = Captions::new(width, status.mode);
        for band in 0..25u8 {
            let mut ink = Ink { quads: &mut frame.over, top: band as i32 * havoc::render::BAND_HEIGHT as i32, captions, shift };
            havoc::hud::draw(band, &mut ink, &status, o.serial);
            if o.paused {
                havoc::hud::draw_paused(band, &mut ink);
            }
        }

        // The cockpit readouts: sprites on the C64, in front of the bitmap; here in the picture's
        // corners. In co-op the left corners are the first player's score and shield and the right ones
        // the second's.
        let first = DisplayState::from_hud(&status, o.serial, o.fps_tenths);
        let coop = game.coop();
        let second = if coop {
            game.swap_seats();
            let hud = game.hud();
            game.swap_seats();
            DisplayState::from_hud(&hud, o.serial, None)
        } else {
            first
        };
        for corner in 0..4u8 {
            let (shown, state) = if coop { (corner & 2, if corner & 1 != 0 { &second } else { &first }) } else { (corner, &first) };
            let (x, y) = readout_place(width, corner);
            let mut readout = Readout { quads: &mut frame.over, x: x as f32 + shift.0, y: y as f32 + shift.1, accent: state.accent(shown) };
            hud_sprites::draw_corner(shown, state, &mut readout);
        }

        // The reticle, over everything.
        if let Some((x, y)) = aim {
            frame.over.push(Quad::fill([x.floor() + shift.0, y.floor() + shift.1, 2.0, 2.0], colour(RETICLE)));
        }
        (frame, drawn)
    }
}

/// Where a cockpit readout's top left corner lies in a picture `width` pixels across: corners 0 and 1
/// at the top (left and right), 2 and 3 at the bottom.
fn readout_place(width: u32, corner: u8) -> (i32, i32) {
    let x = if corner & 1 == 0 { SAFE.0 } else { width as i32 - SAFE.0 - READOUT_SIZE.0 * CAPTION_PIXEL.0 };
    let y = if corner & 2 == 0 { SAFE.1 + CAPTION_PIXEL.1 * READOUT_TOP } else { LINES as i32 - SAFE.1 - CAPTION_PIXEL.1 * (C64_HEIGHT as i32 - READOUT_BOTTOM) };
    (x, y)
}

/// `havoc::hud`'s band-local canvas as fills: rows are band rows, colours carry `HUD_INK`.
struct Ink<'a> {
    quads: &'a mut Vec<Quad>,
    /// The band's first caption row.
    top: i32,
    captions: Captions,
    shift: (f32, f32),
}

impl Ink<'_> {
    fn fill(&mut self, row: usize, first: usize, end: usize, color: u8, reach: bool) {
        let Some((y, h)) = self.captions.lines(self.top + row as i32) else { return };
        let (x, w) = self.captions.across(first as i32, end as i32, reach);
        if w > 0 {
            self.quads.push(Quad::fill([x as f32 + self.shift.0, y as f32 + self.shift.1, w as f32, h as f32], colour(color)));
        }
    }
}

impl Canvas for Ink<'_> {
    fn span(&mut self, row: usize, first: usize, end: usize, color: u8) { self.fill(row, first, end, color, true); }

    fn plot(&mut self, row: usize, x: usize, color: u8) { self.fill(row, x, x + 1, color, false); }

    /// A glyph's lit pixels, a run at a time.
    fn glyph(&mut self, row: usize, x: usize, rows: &[u8; 5], color: u8) {
        for (dy, &bits) in rows.iter().enumerate() {
            let (first, end) = match bits & 7 {
                0 => continue,
                // Two pixels with a gap between them.
                5 => {
                    self.plot(row + dy, x, color);
                    (2, 3)
                }
                b => (b.leading_zeros() as usize - 5, 3 - b.trailing_zeros() as usize),
            };
            self.fill(row + dy, x + first, x + end, color, false);
        }
    }
}

/// A cockpit corner as fills at its place in the picture, a sprite pixel a caption pixel.
struct Readout<'a> {
    quads: &'a mut Vec<Quad>,
    x: f32,
    y: f32,
    accent: u8,
}

impl hud_sprites::Surface for Readout<'_> {
    fn pixel(&mut self, x: u8, y: u8, color: u8) { self.span(x, x + 1, y, color); }

    fn span(&mut self, left: u8, right: u8, y: u8, color: u8) {
        let index = match color {
            1 => SPRITE_GREY,
            2 => self.accent,
            _ => SPRITE_WHITE,
        };
        if right > left {
            let (sx, sy) = (CAPTION_PIXEL.0 as f32, CAPTION_PIXEL.1 as f32);
            self.quads.push(Quad::fill([self.x + sx * left as f32, self.y + sy * y as f32, sx * (right - left) as f32, sy], colour(index)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use havoc::host;

    #[test]
    fn the_splash_decodes_to_the_sixteen_colours() {
        let pixels = splash_pixels(SPLASH);
        assert_eq!(pixels.len(), 32_000);
        assert!(pixels.iter().all(|&p| p < 16));
        let used = pixels.iter().fold(0u16, |m, &p| m | 1 << p).count_ones();
        assert!(used >= 6, "a picture, not a flat field: {used} colours");
    }

    /// The picture is 360 lines as wide as the window's shape, in steps of eight, from 4:3 to 12:5.
    #[test]
    fn the_picture_follows_the_window_s_shape() {
        let width = |w, h| picture_for(w, h).width;
        assert_eq!((width(1024, 768), width(1920, 1080), width(3440, 1440), width(600, 900), width(5000, 1000)), (480, 640, 864, 480, 864));
        assert_eq!(picture_for(1280, 1024), Picture { width: 480, height: 360, refresh_mhz: 60_000 });
        assert!((480..=864).step_by(8).all(|w| picture_for(w * 3, 1080).width == w), "each width is reached");
    }

    #[test]
    fn glyph_rows_become_their_runs() {
        let mut quads = Vec::new();
        // Caption row 17 is line 8 + 2 x 17 and caption pixel 10 is pixel 80 + 3 x 10 of 640.
        let mut ink = Ink { quads: &mut quads, top: 16, captions: Captions::new(640, GameMode::Playing), shift: (0.0, 0.0) };
        ink.glyph(1, 10, &[0b111, 0b101, 0b110, 0b011, 0b000], 0x81);
        let rects: Vec<[f32; 4]> = quads.iter().map(|q| q.rect).collect();
        assert_eq!(rects, [[110.0, 42.0, 9.0, 2.0], [110.0, 44.0, 3.0, 2.0], [116.0, 44.0, 3.0, 2.0], [110.0, 46.0, 6.0, 2.0], [113.0, 48.0, 6.0, 2.0]]);
        assert!(quads.iter().all(|q| q.color == colour(1)), "the priority bit is not a colour");
    }

    /// The captions' 200 rows fit the picture's lines in every mode: the rows kept are two lines each,
    /// in order, between the safe margins, and what each screen draws lies in rows that are kept.
    #[test]
    fn the_captions_fit_the_picture() {
        for (mode, drawn) in [
            (GameMode::Title, &[(0, 8), (10, 68), (92, 108), (131, 198)][..]),
            (GameMode::Attract, &[(0, 16), (189, 194)]),
            (GameMode::Victory, &[(0, 8), (9, 27), (177, 199)]),
            (GameMode::Playing, &[(0, 8), (29, 51), (92, 108)]),
            (GameMode::Respawning, &[(0, 8), (78, 115)]),
            (GameMode::GameOver, &[(0, 8), (69, 134)]),
        ] {
            let captions = Captions::new(640, mode);
            let mut next = SAFE.1;
            let mut kept = 0;
            for row in 0..200 {
                let Some((y, h)) = captions.lines(row) else { continue };
                // The first row reaches up past the picture's top, the last down past its bottom.
                let (y, h) = match row {
                    0 => (y + h - 2, 2),
                    199 => (y, h - BLEED - SAFE.1),
                    _ => (y, h),
                };
                assert_eq!((y, h), (next, 2), "{mode:?}: row {row}");
                next += 2;
                kept += 1;
            }
            assert_eq!((kept, next), (172, LINES as i32 - SAFE.1), "{mode:?}");
            for &(first, end) in drawn {
                assert!((first..end).all(|row| captions.lines(row).is_some()), "{mode:?}: rows {first}..{end} are drawn");
            }
            // The middle of the layout stays the middle of the picture.
            assert_eq!(captions.lines(100).unwrap().0, LINES as i32 / 2);
            assert_eq!(captions.across(0, 160, true), (-BLEED, 640 + 2 * BLEED));
            assert_eq!(captions.across(0, 160, false), (80, 480));
        }
    }

    #[test]
    fn the_view_keeps_the_c64_s_picture_from_top_to_bottom() {
        use havoc::Vec3;
        for width in [480u32, 640, 864] {
            let view = viewport(width);
            // The C64 shows y/z = 100/133 at its picture's top edge and -100/133 at its bottom.
            assert!(view.project(Vec3 { x: 0.0, y: 1000.0, z: 1330.0 }).1.abs() < 1e-3);
            assert!((view.project(Vec3 { x: 0.0, y: -1000.0, z: 1330.0 }).1 - 360.0).abs() < 1e-3);
            assert_eq!(view.project(Vec3 { x: 0.0, y: 0.0, z: 500.0 }), (width as f32 / 2.0, 180.0));
            // A unit of x/z is 272 pixels whatever the width: a wider picture shows more.
            assert_eq!(view.project(Vec3 { x: 500.0, y: 0.0, z: 500.0 }).0, width as f32 / 2.0 + 272.0);
        }
    }

    #[test]
    fn the_vignette_is_clear_in_the_middle_and_full_in_the_corners() {
        let (w, h) = (640u32, 360u32);
        let alpha = vignette_alpha(w, h);
        let at = |x: u32, y: u32| alpha[(y * w + x) as usize];
        assert_eq!(at(320, 180), 0);
        assert!(at(0, 0) >= 250 && at(639, 359) >= 250);
        assert!((170..220).contains(&at(0, 180)) && at(0, 180) == at(639, 179), "{}", at(0, 180));
        assert!(at(200, 100) < 40, "the ship's part of the picture stays nearly clear");
    }

    /// A hit's flash is the vignette in the colour the C64's border took, fading afterwards; a low shield
    /// glows red; otherwise nothing is mixed in.
    #[test]
    fn the_vignette_flashes_fades_and_glows() {
        let mut painter = Painter::new(1280, 720);
        assert_eq!(painter.vignette_now(0, false, 0), None);
        assert_eq!(painter.vignette_now(7, false, 20), Some((7, FLASH_ALPHA as u8)));
        let (colour, faded) = painter.vignette_now(0, false, 120).unwrap();
        assert!(colour == 7 && (60..160).contains(&faded), "{faded}");
        assert_eq!(painter.vignette_now(0, false, 2000), None);
        let (colour, glow) = painter.vignette_now(0, true, 2100).unwrap();
        assert!(colour == RED && (LOW_ALPHA.0 as u8..=LOW_ALPHA.1 as u8).contains(&glow), "{glow}");
        assert_eq!(painter.vignette_now(2, true, 2120), Some((2, FLASH_ALPHA as u8)), "a hit outshines the glow");
    }

    /// A frame fills the picture's shape, whatever the window's: the sky's colour, the world, the hit's
    /// vignette over all of it, the captions and readouts over that.
    #[test]
    fn a_frame_fills_the_window_s_shape() {
        for (window, width) in [((1024, 768), 480u32), ((1920, 1080), 640), ((3440, 1440), 864), ((600, 900), 480)] {
            let (model, data) = (host::model_bank(0), host::segment_bank(0));
            let (bank, segment) = (AssetBank::new(&model).unwrap(), Segment::new(&data).unwrap());
            let mut game = Game::preview_at(0, 5000);
            for _ in 0..40 {
                game.tick(&segment, &bank);
            }
            game.prepare_damage_feedback_frame();
            let mut painter = Painter::new(640, 480);
            painter.set_window(window.0, window.1);
            let options = Options { paused: false, fps_tenths: None, serial: 0, shake: [3 << 3, 2], time_ms: 0 };
            let (frame, drawn) = painter.frame(&mut game, &bank, &segment, &options);
            assert_eq!((frame.picture.width, frame.picture.height), (width, 360), "{window:?}");
            assert!(drawn.triangles > 20, "{window:?}: {drawn:?}");
            assert_eq!(frame.clear, PALETTE_RGB[(game.sky_color() & 15) as usize]);
            let world = frame.world.as_ref().expect("a world");
            assert_eq!(world.view.centre, [width as f32 / 2.0, 180.0], "at rest the shake moves nothing");
            let vignette = frame.over.iter().position(|q| q.rect == [0.0, 0.0, width as f32, 360.0] && q.image.is_some()).expect("the hit's vignette covers the picture");
            assert_eq!(&frame.over[vignette].color[..3], &PALETTE_RGB[2][..], "in the colour the border flashed");
            assert!(frame.over.len() > vignette + 50, "the captions and readouts over it");
        }
        projection::set_viewport(None);
    }
}
