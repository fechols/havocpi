//! A game frame as the card's commands. The game projects, clips and sorts its triangles on the CPU as
//! it always did; here they are handed to the card instead of the band rasteriser, with everything the
//! C64 put on top: the bitmap-painted captions (`havoc::hud`), the cockpit readouts that were sprites
//! (`havoc::hud_sprites`), the reticle, and the bomb's shake. The CPU writes no pixel.
//!
//! The picture is 360 lines of square pixels, as wide as the window is in proportion
//! (`Mode::fit360`: 480 across at 4:3, 640 at 16:9), and fills the tube: there is no border. The world
//! keeps the C64 picture's view from top to bottom, and a wider picture shows more of it to the sides.
//! The captions keep their 160 x 200 layout, each of its pixels three across and two down, in the
//! middle of the picture; the cockpit readouts sit in the picture's corners. What the C64's border
//! flashed (a hit, a bomb) is a vignette blended over the world, which also glows while the shield is
//! low. Every model is drawn in full at any distance (`havoc::detail`).
use havoc::assets::{AssetBank, Segment};
use havoc::game::{Game, Mode as GameMode};
use havoc::hud_sprites::{self, DisplayState};
use havoc::projection::{self, Viewport};
use havoc::render::{Canvas, Coverage, PALETTE_RGB, Renderer};
use havoc::shadow::ShadowFrame;
use havoc::space_dust::{self, SpaceDustFrame};
use shara_gsp::{Bitmap8, Frame, Gsp, Mode, Ppop, Protect, Rect};

const SPLASH: &[u8; 10_001] = include_bytes!("../../../assets/splash/havoc_splash.bin");
/// The C64's picture, which the captions are laid out in and the splash screen is.
const C64_WIDTH: u32 = havoc::render::WIDTH as u32;
const C64_HEIGHT: u32 = havoc::render::HEIGHT as u32;
/// The picture's lines.
const LINES: u32 = shara_gsp::mode::WIDE360_LINES as u32;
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
/// The palette entry the vignette is filled with (the game's colours are the first sixteen).
const VIGNETTE_ENTRY: u8 = 16;
/// The vignette at its strongest (a hit, a bomb), and how fast it fades once the flash is over.
const FLASH_ALPHA: f32 = 230.0;
const FLASH_FADE_MS: f32 = 140.0;
/// The shield (of 100) at and under which the vignette glows red, and that glow's alpha (it pulses
/// between the two about once a second).
const LOW_SHIELD: u8 = 25;
const LOW_ALPHA: (f32, f32) = (50.0, 110.0);
const RED: u8 = 2;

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
    pub triangles: u16,
    pub dropped: u16,
}

pub struct Painter {
    gsp: Gsp,
    renderer: Box<Renderer>,
    shadows: Box<ShadowFrame>,
    dust: SpaceDustFrame,
    splash: Bitmap8,
    /// The vignette's alpha map for each picture width used so far (the card's store keeps them).
    vignettes: Vec<(u32, Bitmap8)>,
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
        let mut gsp = Gsp::new(Mode::fit360(pixel_w, pixel_h));
        gsp.set_palet(0, &PALETTE_RGB);
        // The overlay plane draws the reticle, in the C64's white.
        gsp.set_overlay_lut([PALETTE_RGB[1], PALETTE_RGB[7], PALETTE_RGB[11]]);
        let splash = gsp.load_bitmap8(&splash_pixels(SPLASH), C64_WIDTH, C64_WIDTH, C64_HEIGHT);
        Painter { gsp, renderer: Box::new(Renderer::new()), shadows: Box::new(ShadowFrame::new()), dust: SpaceDustFrame::EMPTY, splash, vignettes: Vec::new(), flash: (0, 0.0, 0) }
    }

    /// The window's new size: the picture takes its shape with the next frame.
    pub fn set_window(&mut self, pixel_w: u32, pixel_h: u32) {
        let mode = Mode::fit360(pixel_w, pixel_h);
        if mode != *self.gsp.mode() {
            self.gsp.set_mode(mode);
        }
    }

    /// The picture's width in pixels.
    pub fn width(&self) -> u32 { self.gsp.mode().width as u32 }

    /// Starts a frame with `colour` everywhere.
    fn begin(&mut self, colour: u8) {
        let mode = *self.gsp.mode();
        self.gsp.begin_frame();
        self.gsp.env.origin = (0, 0);
        self.gsp.env.clip = Rect::new(0, 0, mode.width as u32, mode.height as u32);
        self.gsp.fill_rect_color(self.gsp.env.clip, colour & 15);
    }

    /// The splash screen, as the C64 shows it while the game loads: its picture over the middle of ours.
    pub fn splash(&mut self) -> Frame {
        self.begin(0);
        let wide = C64_WIDTH * CAPTION_PIXEL.0 as u32;
        let left = (self.width() as i32 - wide as i32) / 2;
        self.gsp.zoom_rect(self.splash, Rect::new(0, 0, C64_WIDTH, C64_HEIGHT), Rect::new(left, 0, wide, LINES));
        self.gsp.take_frame()
    }

    /// The vignette's alpha map for the picture's width, made the first time the width is used.
    fn vignette(&mut self) -> Bitmap8 {
        let width = self.width();
        if let Some(&(_, map)) = self.vignettes.iter().find(|(w, _)| *w == width) {
            return map;
        }
        let map = self.gsp.load_bitmap8(&vignette_alpha(width, LINES), width, width, LINES);
        self.vignettes.push((width, map));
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
        projection::set_viewport(Some(viewport(width)));
        // Every model in full at any distance: the C64's levels of detail are not needed here.
        havoc::detail::set_full(true);
        let r = &mut *self.renderer;
        r.begin(game.sky_color());
        game.render_with_shadows(r, &mut self.shadows, bank, segment);
        // The reticle hides behind the player's own hull.
        let aim = game.reticle_position().filter(|&(x, y)| !o.paused && !r.player_covers(x, y));
        let status = game.hud();
        let drawn = Drawn { triangles: r.triangle_count, dropped: r.dropped };
        let sky = r.clear_color();

        // The shake: the C64's fine scroll, a hires pixel of it a pixel and a half here and a row two.
        let [scroll, border] = o.shake;
        let shift = ((scroll & 7) as i32 * CAPTION_PIXEL.0 / 2, (((scroll >> 3) & 7) as i32 - 3) * CAPTION_PIXEL.1);
        // The sky everywhere, also where the shake uncovers the picture's edge.
        self.begin(sky);
        self.gsp.env.origin = shift;

        // The world: dust first, so every triangle hides it.
        if let Some(dust) = self.dust.prepare(status.section, status.mode, game.travel_time()) {
            for &(x, y) in dust.positions() {
                if y < C64_HEIGHT as f32 {
                    let at = ((x * width as f32 / C64_WIDTH as f32) as i32, (y * LINES as f32 / C64_HEIGHT as f32) as i32);
                    self.gsp.fill_rect_color(Rect::new(at.0, at.1, 2, 2), space_dust::COLOR);
                }
            }
        }
        for c in self.renderer.commands() {
            let protect = match c.coverage {
                Coverage::Plain => Protect::Keep,
                Coverage::Protect => Protect::Set,
                Coverage::Terrain => Protect::Respect,
            };
            self.gsp.fill_triangle(c.points, c.color, protect);
        }

        // The vignette, over the world and under the captions.
        let shield_low = status.mode == GameMode::Playing && status.shield <= LOW_SHIELD;
        if let Some((colour, alpha)) = self.vignette_now(border, shield_low, o.time_ms) {
            let map = self.vignette();
            self.gsp.set_palet_entry(VIGNETTE_ENTRY, PALETTE_RGB[colour as usize]);
            self.gsp.env.origin = (0, 0);
            (self.gsp.env.ppop, self.gsp.env.alpha) = (Ppop::Blend, alpha);
            self.gsp.fill_alpha(map, 0, 0, width, LINES, 0, 0, VIGNETTE_ENTRY);
            (self.gsp.env.ppop, self.gsp.env.alpha) = (Ppop::Replace, 255);
            self.gsp.env.origin = shift;
        }

        // The captions the C64 painted into its bitmap, band by band.
        let captions = Captions::new(width, status.mode);
        for band in 0..25u8 {
            let mut ink = Ink { gsp: &mut self.gsp, top: band as i32 * havoc::render::BAND_HEIGHT as i32, captions };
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
            let mut readout = Readout { gsp: &mut self.gsp, x, y, accent: state.accent(shown) };
            hud_sprites::draw_corner(shown, state, &mut readout);
        }

        // The reticle, on the overlay plane.
        if let Some((x, y)) = aim {
            // Two pixels square, centred on the aim point.
            self.gsp.overlay_fill(Rect::new((x - 1.0).round() as i32 + shift.0, (y - 1.0).round() as i32 + shift.1, 2, 2), 1);
        }
        (self.gsp.take_frame(), drawn)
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
    gsp: &'a mut Gsp,
    /// The band's first caption row.
    top: i32,
    captions: Captions,
}

impl Ink<'_> {
    fn fill(&mut self, row: usize, first: usize, end: usize, color: u8, reach: bool) {
        let Some((y, h)) = self.captions.lines(self.top + row as i32) else { return };
        let (x, w) = self.captions.across(first as i32, end as i32, reach);
        self.gsp.fill_rect_color(Rect::new(x, y, w as u32, h as u32), color & 15);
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
    gsp: &'a mut Gsp,
    x: i32,
    y: i32,
    accent: u8,
}

impl hud_sprites::Surface for Readout<'_> {
    fn pixel(&mut self, x: u8, y: u8, color: u8) { self.span(x, x + 1, y, color); }

    fn span(&mut self, left: u8, right: u8, y: u8, color: u8) {
        let colour = match color {
            1 => SPRITE_GREY,
            2 => self.accent,
            _ => SPRITE_WHITE,
        };
        if right > left {
            let (sx, sy) = CAPTION_PIXEL;
            self.gsp.fill_rect_color(Rect::new(self.x + sx * left as i32, self.y + sy * y as i32, (sx * (right - left) as i32) as u32, sy as u32), colour);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use havoc::host;
    use havoc::render;
    use shara_gsp::op::{ImageKind, triangle_covers};

    #[test]
    fn the_splash_decodes_to_the_sixteen_colours() {
        let pixels = splash_pixels(SPLASH);
        assert_eq!(pixels.len(), 32_000);
        assert!(pixels.iter().all(|&p| p < 16));
        let used = pixels.iter().fold(0u16, |m, &p| m | 1 << p).count_ones();
        assert!(used >= 6, "a picture, not a flat field: {used} colours");
    }

    #[test]
    fn glyph_rows_become_their_runs() {
        let mut gsp = Gsp::new(Mode::wide360(640));
        gsp.take_frame();
        // Caption row 17 is line 8 + 2 x 17 and caption pixel 10 is pixel 80 + 3 x 10 of 640.
        let mut ink = Ink { gsp: &mut gsp, top: 16, captions: Captions::new(640, GameMode::Playing) };
        ink.glyph(1, 10, &[0b111, 0b101, 0b110, 0b011, 0b000], 0x81);
        let f = gsp.take_frame();
        let rects: Vec<Rect> = f.image_cmds.iter().map(|c| c.rect).collect();
        assert_eq!(rects, [Rect::new(110, 42, 9, 2), Rect::new(110, 44, 3, 2), Rect::new(116, 44, 3, 2), Rect::new(110, 46, 6, 2), Rect::new(113, 48, 6, 2)]);
        assert!(f.image_cmds.iter().all(|c| c.fcolor == 1), "the priority bit is not a colour");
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
            let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
            assert!(near(view.project(Vec3::new(0.0, 1000.0, 1330.0)).1, 0.0));
            assert!(near(view.project(Vec3::new(0.0, -1000.0, 1330.0)).1, 360.0));
            assert_eq!(view.project(Vec3::new(0.0, 0.0, 500.0)), (width as f32 / 2.0, 180.0));
            // A unit of x/z is 272 pixels whatever the width: a wider picture shows more.
            assert!(near(view.project(Vec3::new(500.0, 0.0, 500.0)).0, width as f32 / 2.0 + 272.0));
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
    /// glows red; otherwise nothing is blended.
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

    /// A frame fills the picture's shape, whatever the window's, and drops no triangle.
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
            assert_eq!((frame.mode.width as u32, frame.mode.height as u32, frame.mode.pixel_aspect), (width, 360, 1), "{window:?}");
            assert!(drawn.triangles > 20 && drawn.dropped == 0, "{window:?}: {drawn:?}");
            assert_eq!(frame.image_cmds[0].rect, Rect::new(0, 0, width, 360), "the sky fills the picture");
            let blends = frame.image_cmds.iter().filter(|c| c.rect == Rect::new(0, 0, width, 360) && c.fcolor == VIGNETTE_ENTRY).count();
            assert_eq!(blends, 1, "the hit's vignette covers the picture");
            assert_eq!(frame.palette[VIGNETTE_ENTRY as usize], PALETTE_RGB[2]);
        }
        projection::set_viewport(None);
    }

    /// The card's commands paint the picture the game's own band rasteriser paints (before the C64's
    /// cell limit), in the C64's own picture: the same triangles in the same order under the same fill
    /// rule, but for a few dozen edge pixels a frame.
    #[test]
    fn the_card_s_triangles_paint_what_the_band_rasteriser_paints() {
        projection::set_viewport(None);
        let mut worst = 0usize;
        for (stage, distance) in [(0u8, 5000u16), (1, 9000), (3, 26_000), (6, 12_000), (12, 7000), (16, 20_000)] {
            let (model, data) = (host::model_bank(stage), host::segment_bank(stage));
            let (bank, segment) = (AssetBank::new(&model).unwrap(), Segment::new(&data).unwrap());
            let mut game = Game::preview_at(stage, distance);
            for _ in 0..40 {
                game.tick(&segment, &bank);
            }
            game.prepare_damage_feedback_frame();
            let mut renderer = Box::new(Renderer::new());
            let mut shadows = Box::new(ShadowFrame::new());
            renderer.begin(game.sky_color());
            game.render_with_shadows(&mut renderer, &mut shadows, &bank, &segment);
            assert!(renderer.triangle_count > 20 && renderer.dropped == 0, "stage {stage}");

            // The reference: the scene through `render_band_with_ambient`, the top band left as sky.
            let mut reference = vec![0u8; 32_000];
            let mut dust = SpaceDustFrame::EMPTY;
            let status = game.hud();
            let ambient = dust.prepare(status.section, status.mode, game.travel_time());
            let specks: Vec<(f32, f32)> = ambient.iter().flat_map(|d| d.positions().iter().copied()).filter(|&(_, y)| y < C64_HEIGHT as f32).collect();
            for band in 1..25u8 {
                let mut pixels = [0u8; render::BAND_PIXELS];
                renderer.render_band_with_ambient(band, &mut pixels, ambient);
                reference[band as usize * 1280..][..1280].copy_from_slice(&pixels);
            }
            reference[..1280].fill(renderer.clear_color());

            // The card: the sky, the dust and the triangles in the C64's picture, below its top band.
            let mut gsp = Gsp::new(Mode::HAVOC);
            let (px, py, pw, ph) = Mode::HAVOC_PICTURE;
            gsp.begin_frame();
            gsp.env.origin = (px, py);
            gsp.env.clip = Rect::new(px, py, pw, ph);
            gsp.fill_rect_color(Rect::new(0, 0, C64_WIDTH, C64_HEIGHT), renderer.clear_color());
            gsp.env.clip = Rect::new(px, py + render::BAND_HEIGHT as i32, pw, ph - render::BAND_HEIGHT as u32);
            for (x, y) in specks {
                gsp.fill_rect_color(Rect::new(x as i32, y as i32, 1, 1), space_dust::COLOR);
            }
            for c in renderer.commands() {
                let protect = match c.coverage {
                    Coverage::Plain => Protect::Keep,
                    Coverage::Protect => Protect::Set,
                    Coverage::Terrain => Protect::Respect,
                };
                gsp.fill_triangle(c.points, c.color, protect);
            }
            let frame = gsp.take_frame();
            let mut picture = vec![0u8; 32_000];
            let mut protected = vec![false; 32_000];
            for c in &frame.image_cmds {
                for y in c.rect.y..c.rect.bottom() {
                    for x in c.rect.x..c.rect.right() {
                        if c.kind == ImageKind::Triangle && !triangle_covers(&c.tri, x, y) {
                            continue;
                        }
                        let i = ((y - py) * 160 + (x - px)) as usize;
                        if c.protect == Protect::Respect && protected[i] {
                            continue;
                        }
                        picture[i] = c.fcolor;
                        protected[i] |= c.protect == Protect::Set;
                    }
                }
            }
            let differing = picture.iter().zip(&reference).filter(|(a, b)| **a != (**b & 15)).count();
            worst = worst.max(differing);
            // The only differences are pixels whose centre an edge passes within rounding of: the card
            // decides them by its edge functions, the band rasteriser by its stepped edges.
            assert!(differing <= 48, "stage {stage}: {differing} of 32000 pixels differ from the band rasteriser");
        }
        println!("at most {worst} pixel(s) differ from the band rasteriser");
    }
}
