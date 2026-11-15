//! The virtual graphics card (docs/a2410.md), modelled on the Amiga A2410, a TMS34010-class board: the
//! game's art is eight-bit, in a 256-entry palette whose entry 0 is the key colour, and the game draws it
//! with TIGA-style operations (`bitblt` with transparency, fills, zooms, one-bit colour expansion for
//! text) into a frame of wide pixels, with a three-colour overlay at twice the resolution across for the
//! HUD and text. Unlike the A2410 the frame holds colours, not palette entries: the palette is looked up
//! as each pixel is drawn, and a blend mixes in RGB.
//!
//! The card is a command recorder: every operation is clipped here and recorded as a fixed-size command
//! (`op::ImageCmd`, `op::OverlayCmd`); `Gsp::take_frame` hands a frame of commands to the presenter, which
//! draws them on the GPU, one quad per command (`shara-crt`, docs/a2410.md "The card is a GPU program").
//! The CPU never reads or writes a pixel: the frame and the bitmap store exist only on the GPU.
//!
//! The model is the card's *look*: pixel semantics, the palette, the overlay and the display mode. It has
//! no fill-rate or memory budget: every frame is a complete picture, drawn anew.
#![cfg_attr(not(feature = "std"), no_std)]
extern crate alloc;

pub mod font8;
pub mod frame;
pub mod fuzz;
pub mod mode;
pub mod op;
pub mod ops;
pub mod overlay;
pub mod pixel;
pub mod png;

use alloc::vec::Vec;

pub use font8::Font;
pub use mode::{DEFAULT_MODE, MAX_WIDE540, MIN_WIDE540, Mode, OVERLAY_COLOURS, PALETTE_SIZE, TRANSPARENT, VRAM_HEIGHT, VRAM_WIDTH, WIDE540_LINES};
pub use op::{Frame, ImageCmd, MAX_EXTENT, OverlayCmd, PALETTE_COLUMNS, Protect, STORE_START, Upload};
pub use pixel::Ppop;

/// A rectangle in image coordinates (pixels; `w`/`h` may be zero).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: u32, h: u32) -> Rect { Rect { x, y, w, h } }
    pub const fn right(&self) -> i32 { self.x + self.w as i32 }
    pub const fn bottom(&self) -> i32 { self.y + self.h as i32 }
    pub const fn is_empty(&self) -> bool { self.w == 0 || self.h == 0 }
    pub const fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }
    /// The common part of two rectangles (empty when they do not meet).
    pub fn intersect(&self, other: &Rect) -> Rect {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let r = self.right().min(other.right());
        let b = self.bottom().min(other.bottom());
        if r <= x || b <= y { Rect::new(x, y, 0, 0) } else { Rect::new(x, y, (r - x) as u32, (b - y) as u32) }
    }
    /// Whether `other` lies entirely inside this rectangle.
    pub const fn covers(&self, other: &Rect) -> bool {
        other.x >= self.x && other.y >= self.y && other.right() <= self.right() && other.bottom() <= self.bottom()
    }
}

/// An eight-bit bitmap in the card's bitmap store: a handle, not memory. `w` x `h` pixels from byte `base`,
/// rows of `pitch` bytes. Made by `Gsp::load_bitmap8`; sub-views (`sub`) are offset arithmetic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bitmap8 {
    pub base: u32,
    pub pitch: u32,
    pub w: u32,
    pub h: u32,
}

impl Bitmap8 {
    /// The `w` x `h` part of the bitmap at (x, y).
    pub fn sub(&self, x: u32, y: u32, w: u32, h: u32) -> Bitmap8 {
        assert!(x + w <= self.w && y + h <= self.h, "a sub-view lies inside its bitmap");
        Bitmap8 { base: self.base + y * self.pitch + x, pitch: self.pitch, w, h }
    }
}

/// A sprite with soft edges: an eight-bit colour bitmap and its eight-bit alpha map (0 transparent, 255
/// opaque), the same size, in the bitmap store. Drawn with `Ppop::Blend` the map scales the drawing
/// environment's alpha per pixel (docs/a2410.md "Blending"). The two always have
/// the same shape (`new` checks it), so a map is read only where the colour is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bitmap8A {
    color: Bitmap8,
    alpha: Bitmap8,
}

impl Bitmap8A {
    /// A colour bitmap with its alpha map; `None` unless both are `w` x `h`.
    pub const fn new(color: Bitmap8, alpha: Bitmap8) -> Option<Bitmap8A> {
        if color.w == alpha.w && color.h == alpha.h { Some(Bitmap8A { color, alpha }) } else { None }
    }
    pub const fn color(&self) -> Bitmap8 { self.color }
    pub const fn alpha(&self) -> Bitmap8 { self.alpha }
    pub const fn w(&self) -> u32 { self.color.w }
    pub const fn h(&self) -> u32 { self.color.h }

    /// The `w` x `h` part of both bitmaps at (x, y).
    pub fn sub(&self, x: u32, y: u32, w: u32, h: u32) -> Bitmap8A {
        Bitmap8A { color: self.color.sub(x, y, w, h), alpha: self.alpha.sub(x, y, w, h) }
    }
}

/// A one-bit bitmap in the bitmap store (most significant bit first, rows of `pitch` bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bitmap1 {
    pub base: u32,
    pub pitch: u32,
    pub w: u32,
    pub h: u32,
}

impl Bitmap1 {
    /// The `w` x `h` part at (x, y); `x` is a whole number of bytes.
    pub fn sub(&self, x: u32, y: u32, w: u32, h: u32) -> Bitmap1 {
        assert!(x.is_multiple_of(8) && x + w <= self.w && y + h <= self.h, "a sub-view lies inside its bitmap, byte-aligned");
        Bitmap1 { base: self.base + y * self.pitch + x / 8, pitch: self.pitch, w, h }
    }
}

/// The drawing environment TIGA's graphics attribute functions set (`set_ppop`, `transp_on`,
/// `set_clip_rect`, `set_draw_origin`, `set_colors`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrawEnv {
    pub ppop: Ppop,
    /// Transparency: a source pixel of 0 (the key colour) is not drawn.
    pub transparent: bool,
    /// Clip window in image coordinates.
    pub clip: Rect,
    /// Drawing origin added to every coordinate.
    pub origin: (i32, i32),
    pub fcolor: u8,
    pub bcolor: u8,
    /// `Ppop::Blend`: the alpha of the source over the frame, 0..=255.
    pub alpha: u8,
}

/// Counters of one frame's drawing (telemetry only: the card has no budget).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameStats {
    pub ops: u32,
    /// Destination pixels visited by image operations (after clipping).
    pub pixels: u32,
    pub overlay_pixels: u32,
}

/// The card: its registers (palette, overlay colours, mode, drawing environment) and the commands recorded
/// since the last `take_frame`. The frame and the bitmap store live on the GPU, where the presenter draws
/// the commands.
pub struct Gsp {
    palette: [[u8; 3]; PALETTE_SIZE],
    overlay_palette: [[u8; 3]; OVERLAY_COLOURS],
    mode: Mode,
    stats: FrameStats,
    image_cmds: Vec<ImageCmd>,
    overlay_cmds: Vec<OverlayCmd>,
    uploads: Vec<Upload>,
    store_len: u32,
    /// The serial of the last frame taken (0 before the first).
    serial: u64,
    font: Font,
    /// The drawing environment, set directly (TIGA's attribute functions are field writes).
    pub env: DrawEnv,
}

impl Gsp {
    /// A card in `mode` with a black palette whose entry 1 is white, the system font in the bitmap store,
    /// and the default drawing environment (replace, opaque, the whole coordinate space as the clip
    /// window).
    pub fn new(mode: Mode) -> Gsp {
        assert!(mode.width as usize <= VRAM_WIDTH && mode.height as usize <= VRAM_HEIGHT);
        let mut palette = [[0u8; 3]; PALETTE_SIZE];
        palette[1] = [255, 255, 255];
        let mut gsp = Gsp {
            palette,
            overlay_palette: [[255, 255, 255], [255, 200, 64], [32, 32, 48]],
            mode,
            stats: FrameStats::default(),
            image_cmds: Vec::new(),
            overlay_cmds: Vec::new(),
            uploads: Vec::new(),
            store_len: STORE_START,
            serial: 0,
            font: font8::system(Bitmap1 { base: 0, pitch: 1, w: 8, h: 8 }),
            env: DrawEnv { ppop: Ppop::Replace, transparent: false, clip: Rect::new(0, 0, VRAM_WIDTH as u32, VRAM_HEIGHT as u32), origin: (0, 0), fcolor: 1, bcolor: 0, alpha: 255 },
        };
        let glyphs = gsp.load_bitmap1(&font8::SYSTEM_GLYPHS, 1, 8, font8::SYSTEM_GLYPHS.len() as u32);
        gsp.font = font8::system(glyphs);
        gsp
    }

    pub const fn mode(&self) -> &Mode { &self.mode }
    /// Switches the video mode (TIGA `set_videomode`: the card's sync is programmable). The bitmap store
    /// keeps its contents; the frame and the overlay take the new mode's size with the next frame.
    pub fn set_mode(&mut self, mode: Mode) {
        assert!(mode.width as usize <= VRAM_WIDTH && mode.height as usize <= VRAM_HEIGHT);
        self.mode = mode;
    }
    pub const fn stats(&self) -> FrameStats { self.stats }
    pub const fn palette(&self) -> &[[u8; 3]; PALETTE_SIZE] { &self.palette }
    /// The card's 8 x 8 system font (in the bitmap store since power-on).
    pub const fn system_font(&self) -> Font { self.font }

    /// Copies `data` into the bitmap store as a `w` x `h` eight-bit bitmap with rows of `pitch` bytes
    /// (TIGA's `gsp_malloc` + `host2gsp`): the bytes travel to the presenter with the next frame, once.
    pub fn load_bitmap8(&mut self, data: &[u8], pitch: u32, w: u32, h: u32) -> Bitmap8 {
        let base = self.load(data, pitch, w, h);
        Bitmap8 { base, pitch, w, h }
    }

    /// Copies a soft-edged sprite into the bitmap store: `color` and `alpha` are `w` x `h` eight-bit
    /// bitmaps with rows of `pitch` bytes (two uploads).
    pub fn load_bitmap8a(&mut self, color: &[u8], alpha: &[u8], pitch: u32, w: u32, h: u32) -> Bitmap8A {
        let (color, alpha) = (self.load_bitmap8(color, pitch, w, h), self.load_bitmap8(alpha, pitch, w, h));
        Bitmap8A { color, alpha }
    }

    /// Copies `data` into the bitmap store as a `w` x `h` one-bit bitmap (MSB first, rows of `pitch`
    /// bytes).
    pub fn load_bitmap1(&mut self, data: &[u8], pitch: u32, w: u32, h: u32) -> Bitmap1 {
        let base = self.load(data, pitch, w.div_ceil(8), h);
        Bitmap1 { base, pitch, w, h }
    }

    fn load(&mut self, data: &[u8], pitch: u32, row_bytes: u32, h: u32) -> u32 {
        assert!(row_bytes > 0 && h > 0 && row_bytes <= pitch, "a bitmap has pixels, and rows no longer than its pitch");
        let need = (h - 1) as usize * pitch as usize + row_bytes as usize;
        assert!(data.len() >= need, "the bitmap's bytes are all there");
        assert!(self.store_len as usize + need <= u32::MAX as usize - 3, "the bitmap store is addressed in 32 bits");
        let base = self.store_len;
        let bytes = data[..need].to_vec();
        self.store_len = (base + need as u32).next_multiple_of(4);
        self.uploads.push(Upload { base, bytes });
        base
    }

    /// Bytes of the bitmap store in use.
    pub const fn store_len(&self) -> u32 { self.store_len }

    pub(crate) fn record(&mut self, cmd: ImageCmd) { self.image_cmds.push(cmd); }

    pub(crate) fn record_overlay(&mut self, cmd: OverlayCmd) { self.overlay_cmds.push(cmd); }

    pub(crate) fn overlay_bounds(&self) -> Rect { Rect::new(0, 0, self.mode.overlay_width as u32, self.mode.height as u32) }

    /// Starts a frame: the counters restart. Recorded commands are untouched: they belong to whichever
    /// frame `take_frame` hands over next.
    pub fn begin_frame(&mut self) { self.stats = FrameStats::default(); }

    /// Hands the frame to the presenter: the palette and mode as they stand, every command recorded since
    /// the last call and the pending bitmap uploads, stamped with a serial the presenter applies exactly
    /// once.
    pub fn take_frame(&mut self) -> Frame {
        let previous = self.serial;
        self.serial += 1;
        Frame {
            serial: self.serial,
            previous,
            mode: self.mode,
            palette: self.palette,
            overlay_palette: self.overlay_palette,
            image_cmds: core::mem::take(&mut self.image_cmds),
            overlay_cmds: core::mem::take(&mut self.overlay_cmds),
            uploads: core::mem::take(&mut self.uploads),
        }
    }

    /// Writes one palette entry (TIGA `set_palet_entry`). The palette is looked up as a frame is drawn:
    /// the write colours the whole of the next frame taken, and nothing of the frames before it.
    pub fn set_palet_entry(&mut self, index: u8, rgb: [u8; 3]) { self.palette[index as usize] = rgb; }

    /// Writes `entries` from `index` on (TIGA `set_palet`), trimmed to the palette's end.
    pub fn set_palet(&mut self, index: u8, entries: &[[u8; 3]]) {
        for (i, rgb) in entries.iter().enumerate() {
            let slot = index as usize + i;
            if slot >= PALETTE_SIZE {
                break;
            }
            self.set_palet_entry(slot as u8, *rgb);
        }
    }

    /// The overlay's colours 1, 2 and 3.
    pub fn set_overlay_lut(&mut self, lut: [[u8; 3]; OVERLAY_COLOURS]) { self.overlay_palette = lut; }

    pub(crate) fn count(&mut self, pixels: u32) {
        self.stats.ops += 1;
        self.stats.pixels += pixels;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rectangles_intersect() {
        let a = Rect::new(0, 0, 10, 10);
        assert_eq!(a.intersect(&Rect::new(5, 5, 10, 10)), Rect::new(5, 5, 5, 5));
        assert!(a.intersect(&Rect::new(10, 0, 5, 5)).is_empty());
        assert!(a.intersect(&Rect::new(-5, -5, 5, 5)).is_empty());
        assert_eq!(a.intersect(&Rect::new(-5, -5, 8, 8)), Rect::new(0, 0, 3, 3));
        assert!(a.contains(9, 9) && !a.contains(10, 9));
        assert!(a.covers(&Rect::new(2, 2, 8, 8)) && !a.covers(&Rect::new(2, 2, 9, 8)));
    }

    #[test]
    fn a_frame_carries_the_palette_as_it_stands_when_taken() {
        let mut gsp = Gsp::new(Mode::VGA_WIDE);
        gsp.begin_frame();
        gsp.set_palet_entry(5, [1, 2, 3]);
        gsp.fill_rect_color(Rect::new(0, 0, 4, 4), 5);
        gsp.set_palet_entry(5, [4, 5, 6]);
        assert_eq!(gsp.palette()[5], [4, 5, 6]);
        let f = gsp.take_frame();
        assert_eq!(f.palette[5], [4, 5, 6], "one palette per frame: the last write colours all of it");
        gsp.set_palet(254, &[[7, 7, 7], [8, 8, 8], [9, 9, 9]]);
        let g = gsp.take_frame();
        assert_eq!((g.palette[254], g.palette[255], g.palette[5]), ([7, 7, 7], [8, 8, 8], [4, 5, 6]), "trimmed to the palette's end");
        gsp.set_overlay_lut([[1, 1, 1], [2, 2, 2], [3, 3, 3]]);
        assert_eq!(gsp.take_frame().overlay_palette[2], [3, 3, 3]);
    }

    #[test]
    fn a_mode_switch_keeps_the_recorded_commands() {
        let mut gsp = Gsp::new(Mode::wide540(360));
        let _ = gsp.take_frame();
        gsp.fill_rect(4, 4, 0, 0);
        gsp.overlay_fill(Rect::new(0, 0, 10, 10), 2);
        gsp.set_mode(Mode::wide540(645));
        gsp.overlay_fill(Rect::new(1280, 0, 100, 10), 1);
        let f = gsp.take_frame();
        assert_eq!(f.mode, Mode::wide540(645));
        assert_eq!((f.image_cmds.len(), f.overlay_cmds.len()), (1, 2));
        assert_eq!(f.overlay_cmds[1].rect, Rect::new(1280, 0, 10, 10), "the overlay clips to the new mode's screen");
    }

    #[test]
    fn power_on_loads_the_font_and_draws_nothing() {
        let mut gsp = Gsp::new(Mode::VGA_WIDE);
        let f = gsp.take_frame();
        assert_eq!(f.previous, 0, "the first frame of a card");
        assert!(f.image_cmds.is_empty() && f.overlay_cmds.is_empty(), "every frame starts cleared: nothing to record");
        assert_eq!(f.uploads.len(), 1, "the system font");
        assert_eq!((f.uploads[0].base, f.uploads[0].bytes.as_slice()), (STORE_START, &font8::SYSTEM_GLYPHS[..]));
        assert_eq!(gsp.stats(), FrameStats::default(), "power-on is not drawing");
        let g = gsp.take_frame();
        assert_eq!((f.serial, g.previous, g.serial), (1, 1, 2), "each card numbers its own frames");
        assert!(g.uploads.is_empty(), "everything is handed over once, in order");
    }

    #[test]
    fn bitmaps_are_store_handles_with_sub_views() {
        let mut gsp = Gsp::new(Mode::VGA_WIDE);
        let first = gsp.store_len();
        let a = gsp.load_bitmap8(&[1, 2, 3, 4, 5, 6], 3, 3, 2);
        assert_eq!(a, Bitmap8 { base: first, pitch: 3, w: 3, h: 2 });
        let b = gsp.load_bitmap8(&[9; 5], 5, 5, 1);
        assert_eq!(b.base, (first + 6).next_multiple_of(4), "four-byte aligned");
        assert_eq!(a.sub(1, 1, 2, 1), Bitmap8 { base: first + 4, pitch: 3, w: 2, h: 1 });
        assert!(std::panic::catch_unwind(|| a.sub(2, 0, 2, 1)).is_err());
        let bits = gsp.load_bitmap1(&[0xff, 0x0f, 0xf0, 0x00], 2, 16, 2);
        assert_eq!(bits.sub(8, 1, 8, 1), Bitmap1 { base: bits.base + 3, pitch: 2, w: 8, h: 1 });
        let soft = gsp.load_bitmap8a(&[1, 2, 3, 4], &[9, 8, 7, 6], 2, 2, 2);
        assert_eq!(soft.sub(1, 0, 1, 2).alpha(), soft.alpha().sub(1, 0, 1, 2), "a sub-view cuts both");
        assert_eq!(Bitmap8A::new(a, b), None, "an alpha map has its colour bitmap's shape");
        assert_eq!(Bitmap8A::new(soft.color(), soft.alpha()), Some(soft));
    }
}
