//! A game frame as the card's commands. The game projects, clips and sorts its triangles on the CPU as
//! it always did; here they are handed to the card instead of the band rasteriser, with everything the
//! C64 put on top: the bitmap-painted captions (`havoc::hud`), the cockpit readouts that were sprites
//! (`havoc::hud_sprites`), the reticle, the border, and the bomb's shake. The CPU writes no pixel.
//!
//! The picture is the C64's: 160 x 200 wide pixels (`Mode::HAVOC_PICTURE`) inside the border. The
//! cell limit of the C64's bitmap mode is gone: any of the sixteen colours on any pixel.
use havoc::assets::{AssetBank, Segment};
use havoc::game::Game;
use havoc::hud_sprites::{self, CORNER_POSITIONS, DisplayState};
use havoc::render::{self, Canvas, Coverage, PALETTE_RGB, PlayerPixelProbe, Renderer};
use havoc::shadow::ShadowFrame;
use havoc::space_dust::{self, SpaceDustFrame};
use shara_gsp::{Bitmap8, Frame, Gsp, Mode, Protect, Rect};

const SPLASH: &[u8; 10_001] = include_bytes!("../../../assets/splash/havoc_splash.bin");
const WIDTH: u32 = render::WIDTH as u32;
const HEIGHT: u32 = render::HEIGHT as u32;
/// The C64's shared sprite colours: the gauges' grey and the text's white.
const SPRITE_GREY: u8 = 12;
const SPRITE_WHITE: u8 = 1;

/// What the platform adds to a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    pub paused: bool,
    /// Frames per second in tenths, when the readout is on.
    pub fps_tenths: Option<u16>,
    /// The blink clock: the C64 counted its drawn frames, about nine a second.
    pub serial: u16,
    /// `BombEffect::sample`: the fine scroll (x in bits 0-2 in hires pixels, y in bits 3-5, 3 at rest)
    /// and the border colour.
    pub shake: [u8; 2],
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
}

/// The splash screen's 160 x 200 colour indices from the C64's bitmap format: 8000 bytes of bitmap
/// (two bits a pixel, cell by cell), 1000 of screen RAM, 1000 of colour RAM and the background colour.
pub fn splash_pixels(image: &[u8; 10_001]) -> Vec<u8> {
    let mut pixels = vec![0u8; (WIDTH * HEIGHT) as usize];
    for cell in 0..1000 {
        let (cx, cy) = (cell % 40, cell / 40);
        let colours = [image[10_000] & 15, image[8000 + cell] >> 4, image[8000 + cell] & 15, image[9000 + cell] & 15];
        for row in 0..8 {
            let bits = image[cell * 8 + row];
            for column in 0..4 {
                pixels[(cy * 8 + row) * WIDTH as usize + cx * 4 + column] = colours[(bits >> (6 - column * 2) & 3) as usize];
            }
        }
    }
    pixels
}

impl Painter {
    pub fn new() -> Painter {
        let mut gsp = Gsp::new(Mode::HAVOC);
        gsp.set_palet(0, &PALETTE_RGB);
        // The overlay plane draws the reticle: one hires pixel of the C64's white.
        gsp.set_overlay_lut([PALETTE_RGB[1], PALETTE_RGB[7], PALETTE_RGB[11]]);
        let splash = gsp.load_bitmap8(&splash_pixels(SPLASH), WIDTH, WIDTH, HEIGHT);
        Painter { gsp, renderer: Box::new(Renderer::new()), shadows: Box::new(ShadowFrame::new()), dust: SpaceDustFrame::EMPTY, splash }
    }

    /// Starts a frame with the border's colour everywhere.
    fn begin(&mut self, border: u8) {
        let mode = *self.gsp.mode();
        self.gsp.begin_frame();
        self.gsp.env.origin = (0, 0);
        self.gsp.env.clip = Rect::new(0, 0, mode.width as u32, mode.height as u32);
        self.gsp.fill_rect_color(self.gsp.env.clip, border & 15);
    }

    /// Sets the origin to the picture moved by the fine scroll (`dx` wide pixels right, `dy` rows down)
    /// and the clip window to its rows from `top` down, inside the picture's place in the border.
    fn window(&mut self, (dx, dy): (i32, i32), top: i32) {
        let (px, py, pw, ph) = Mode::HAVOC_PICTURE;
        self.gsp.env.origin = (px + dx, py + dy);
        self.gsp.env.clip = Rect::new(px + dx, py + dy + top, pw, ph - top as u32).intersect(&Rect::new(px, py, pw, ph));
    }

    /// The splash screen, as the C64 shows it while the game loads.
    pub fn splash(&mut self) -> Frame {
        self.begin(0);
        self.window((0, 0), 0);
        self.gsp.bitblt(self.splash, 0, 0, WIDTH, HEIGHT, 0, 0);
        self.gsp.take_frame()
    }

    /// Draws the game as it stands. Call `Game::prepare_damage_feedback_frame` first, once per frame.
    pub fn frame(&mut self, game: &mut Game, bank: &AssetBank<'_>, segment: &Segment<'_>, o: &Options) -> (Frame, Drawn) {
        let r = &mut *self.renderer;
        r.begin(game.sky_color());
        game.render_with_shadows(r, &mut self.shadows, bank, segment);
        // The reticle hides behind the player's own hull.
        let aim = game.reticle_position().filter(|_| !o.paused);
        let mut probe = PlayerPixelProbe::new([aim, None, None]);
        r.probe_player_pixels(&mut probe);
        let aim = aim.filter(|_| !probe.covered(0));
        let status = game.hud();
        let drawn = Drawn { triangles: r.triangle_count, dropped: r.dropped };
        let sky = r.clear_color();

        let [scroll, border] = o.shake;
        let shift = (((scroll & 7) / 2) as i32, ((scroll >> 3) & 7) as i32 - 3);
        self.begin(border);
        // The C64's background colour is the frame's sky, also where the scroll uncovers the picture's edge.
        let (px, py, pw, ph) = Mode::HAVOC_PICTURE;
        self.gsp.env.origin = (px, py);
        self.gsp.env.clip = Rect::new(px, py, pw, ph);
        self.gsp.fill_rect_color(Rect::new(0, 0, WIDTH, HEIGHT), sky);

        // The world, below the top band (the GUI's): dust first, so every triangle hides it.
        self.window(shift, render::BAND_HEIGHT as i32);
        let (travel, fine) = game.travel_time();
        if let Some(dust) = self.dust.prepare_fine(status.section, status.mode, travel, fine) {
            for &(x, y) in dust.positions() {
                if (y as u32) < HEIGHT {
                    self.gsp.fill_rect_color(Rect::new(x as i32, y as i32, 1, 1), space_dust::COLOR);
                }
            }
        }
        for c in self.renderer.commands() {
            let protect = match c.coverage {
                Coverage::Plain => Protect::Keep,
                Coverage::Protect => Protect::Set,
                Coverage::Terrain => Protect::Respect,
            };
            self.gsp.fill_triangle(c.points.map(|(x, y)| (x as i32, y as i32)), c.color, protect);
        }

        // The captions the C64 painted into its bitmap, band by band.
        self.window(shift, 0);
        for band in 0..25u8 {
            let mut ink = Ink { gsp: &mut self.gsp, top: band as i32 * render::BAND_HEIGHT as i32 };
            havoc::hud::draw(band, &mut ink, &status, o.serial);
            if o.paused {
                havoc::hud::draw_paused(band, &mut ink);
            }
        }

        // The cockpit readouts: sprites on the C64, in front of the bitmap. In co-op the left corners
        // are the first player's score and shield and the right ones the second's.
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
            let (x, y) = CORNER_POSITIONS[corner as usize];
            let mut readout = Readout { gsp: &mut self.gsp, x: x as i32, y: y as i32, accent: state.accent(shown) };
            hud_sprites::draw_corner(shown, state, &mut readout);
        }

        // The reticle: the left hires half of its wide pixel, on the overlay plane.
        if let Some((x, y)) = aim {
            let (sx, sy) = ((px + x as i32) * 2 + (scroll & 7) as i32, py + y as i32 + shift.1);
            if Rect::new(px * 2, py, pw * 2, ph).contains(sx, sy) {
                self.gsp.overlay_fill(Rect::new(sx, sy, 1, 1), 1);
            }
        }
        (self.gsp.take_frame(), drawn)
    }
}

/// `havoc::hud`'s band-local canvas as fills: rows are band rows, colours carry `HUD_INK`.
struct Ink<'a> {
    gsp: &'a mut Gsp,
    /// The band's first picture row.
    top: i32,
}

impl Canvas for Ink<'_> {
    fn span(&mut self, row: usize, first: usize, end: usize, color: u8) {
        self.gsp.fill_rect_color(Rect::new(first as i32, self.top + row as i32, (end - first) as u32, 1), color & 15);
    }

    fn plot(&mut self, row: usize, x: usize, color: u8) { self.span(row, x, x + 1, color); }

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
            self.span(row + dy, x + first, x + end, color);
        }
    }
}

/// A cockpit corner as fills at its place in the picture.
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
            self.gsp.fill_rect_color(Rect::new(self.x + left as i32, self.y + y as i32, (right - left) as u32, 1), colour);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use havoc::host;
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
        let mut gsp = Gsp::new(Mode::HAVOC);
        gsp.take_frame();
        let mut ink = Ink { gsp: &mut gsp, top: 16 };
        ink.glyph(1, 10, &[0b111, 0b101, 0b110, 0b011, 0b000], 0x81);
        let f = gsp.take_frame();
        let rects: Vec<Rect> = f.image_cmds.iter().map(|c| c.rect).collect();
        assert_eq!(rects, [Rect::new(10, 17, 3, 1), Rect::new(10, 18, 1, 1), Rect::new(12, 18, 1, 1), Rect::new(10, 19, 2, 1), Rect::new(11, 20, 2, 1)]);
        assert!(f.image_cmds.iter().all(|c| c.fcolor == 1), "the priority bit is not a colour");
    }

    /// The card's commands paint the picture the game's own band rasteriser paints (before the C64's
    /// cell limit): the same triangles in the same order under the same fill rule, but for a few dozen
    /// edge pixels a frame.
    #[test]
    fn a_frame_s_commands_paint_what_the_band_rasteriser_paints() {
        let mut worst = 0usize;
        for (stage, distance) in [(0u8, 5000u16), (1, 9000), (3, 26_000), (6, 12_000), (12, 7000), (16, 20_000)] {
            let (model, data) = (host::model_bank(stage), host::segment_bank(stage));
            let (bank, segment) = (AssetBank::new(&model).unwrap(), Segment::new(&data).unwrap());
            let mut game = Game::preview_at(stage, distance);
            for _ in 0..40 {
                game.tick(&segment, &bank);
            }
            game.prepare_damage_feedback_frame();
            let mut painter = Painter::new();
            let options = Options { paused: false, fps_tenths: None, serial: 0, shake: [3 << 3, 0] };
            let (frame, drawn) = painter.frame(&mut game, &bank, &segment, &options);
            assert!(drawn.triangles > 20 && drawn.dropped == 0, "stage {stage}: {drawn:?}");

            // The reference: the same scene through `render_band_with_ambient`, the top band left as sky.
            let mut reference = vec![0u8; 32_000];
            let mut dust = SpaceDustFrame::EMPTY;
            let status = game.hud();
            let (travel, fine) = game.travel_time();
            let ambient = dust.prepare_fine(status.section, status.mode, travel, fine);
            for band in 1..25u8 {
                let mut pixels = [0u8; render::BAND_PIXELS];
                painter.renderer.render_band_with_ambient(band, &mut pixels, ambient);
                reference[band as usize * 1280..][..1280].copy_from_slice(&pixels);
            }
            reference[..1280].fill(painter.renderer.clear_color());

            // The commands, replayed up to the first caption (the world's last command is a triangle
            // or a speck; the captions begin with the top band's black strip).
            let (px, py, ..) = Mode::HAVOC_PICTURE;
            let mut picture = vec![0u8; 32_000];
            let mut protected = vec![false; 32_000];
            let world_end = frame.image_cmds.iter().rposition(|c| c.kind == ImageKind::Triangle).unwrap() + 1;
            for c in &frame.image_cmds[1..world_end] {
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
            // The only differences are pixels whose centre an edge passes through exactly: the card decides
            // them by the exact rule, the band rasteriser by the rounding of its 16-bit edge steps.
            assert!(differing <= 48, "stage {stage}: {differing} of 32000 pixels differ from the band rasteriser");
        }
        println!("at most {worst} pixel(s) differ from the band rasteriser");
    }
}
