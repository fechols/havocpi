//! The card's command stream: what `Gsp` records instead of writing pixels, and what the presenter
//! (`shara-crt`) draws. Every command is already clipped; its rectangle is the exact set of destination
//! pixels it may write. The presenter draws one quad per command, in order, image commands first and
//! overlay commands over them (docs/a2410.md "The card is a GPU program").
//!
//! The commands are fixed-size words (`ImageCmd::words`, `OverlayCmd::words`), the layout the card's
//! shaders read (`crates/shara-crt/shaders/card.vert`).
use alloc::vec::Vec;

use crate::{DrawEnv, Mode, OVERLAY_COLOURS, PALETTE_SIZE, Ppop, Rect};

/// The first byte of the bitmap store a bitmap may take: offset 0 means "no alpha map" in a command.
pub const STORE_START: u32 = 4;
/// The largest bitmap side and zoom extent (TIGA's coordinates are 16-bit): products of two of them fit
/// 32 bits, so the shaders compute in 32-bit integers.
pub const MAX_EXTENT: u32 = 65_535;
/// Words in an encoded command (image or overlay).
pub const CMD_WORDS: usize = 16;
/// Columns of the palette the shaders look colours up in: the 256 entries, then the overlay colours
/// (overlay value `v` is column `OVERLAY_COLUMN + v`).
pub const PALETTE_COLUMNS: usize = PALETTE_SIZE + OVERLAY_COLOURS;
pub const OVERLAY_COLUMN: u32 = PALETTE_SIZE as u32 - 1;
/// Command flags (bits 8.. of word 0): entry 0 of the source is not drawn; the colour blends over the
/// frame; the rectangle is in scan pixels (an overlay command) and not in wide image pixels.
pub const FLAG_TRANSPARENT: u32 = 1;
pub const FLAG_BLEND: u32 = 2;
pub const FLAG_SCAN: u32 = 4;

/// What an image command draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ImageKind {
    /// Every pixel of the rect takes `fcolor`.
    Fill = 0,
    /// An eight-bit bitmap: pixel (x, y) of the rect reads the store at `base + (sy + y - rect.y) * pitch +
    /// sx + x - rect.x`.
    Blit = 1,
    /// A one-bit bitmap expanded to `fcolor` (1) and `bcolor` (0), addressed as `Blit` in bits.
    Expand = 2,
    /// TIGA `zoom_rect`: nearest replication or collapse of `src_r` onto `dst_r` (see `zoom_source`).
    Zoom = 3,
    /// A filled triangle of `fcolor`: the pixels of the rect (its clipped bounding box) whose centres lie
    /// inside `tri` (see `triangle_covers`).
    Triangle = 4,
}

/// How a Replace command treats the frame's protected pixels (one bit a pixel, clear when a frame
/// starts): H.A.V.O.C.'s terrain never paints over the ships it has already drawn behind it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum Protect {
    /// Draws everywhere and leaves the bits as they are.
    #[default]
    Keep = 0,
    /// Draws everywhere and protects what it draws.
    Set = 1,
    /// Draws only where the frame is not protected.
    Respect = 2,
}

/// One image command. Coordinates are image coordinates after the drawing origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImageCmd {
    pub kind: ImageKind,
    pub ppop: Ppop,
    pub transparent: bool,
    /// The fill colour, or the expansion's colour for 1 bits.
    pub fcolor: u8,
    pub bcolor: u8,
    /// The destination pixels the command may write (clipped, never empty).
    pub rect: Rect,
    /// Source bitmap: byte offset in the store and row pitch in bytes.
    pub base: u32,
    pub pitch: u32,
    /// `Blit`/`Expand`: the source position of `rect`'s top-left. `Zoom`: `src_r`'s top-left.
    pub sx: i32,
    pub sy: i32,
    /// `Zoom`: the unclipped destination's top-left.
    pub ox: i32,
    pub oy: i32,
    /// `Zoom`: the source bitmap's size, `src_r`'s size and `dst_r`'s size.
    pub src_w: u32,
    pub src_h: u32,
    pub zw: u32,
    pub zh: u32,
    pub dw: u32,
    pub dh: u32,
    /// `Ppop::Blend`: the drawing environment's alpha.
    pub alpha: u8,
    /// The alpha map (`Ppop::Blend` only): byte offset in the store and row pitch, 0 for none. It is
    /// read where the colour is (`Blit`: the source position; `Zoom`: the zoomed source position; `Fill`:
    /// `(sx, sy)` at `rect`'s top-left, as a blit); an expansion takes the constant alpha only.
    pub abase: u32,
    pub apitch: u32,
    /// `Triangle`: the three vertices (image coordinates after the origin, not clipped), in pixels:
    /// pixel (x, y) is the square from (x, y) to (x + 1, y + 1).
    pub tri: [(f32, f32); 3],
    /// Replace commands only: the protected pixels (`Protect`).
    pub protect: Protect,
}

impl ImageCmd {
    const fn new(kind: ImageKind, rect: Rect, env: &DrawEnv) -> ImageCmd {
        ImageCmd {
            kind,
            ppop: env.ppop,
            transparent: env.transparent,
            fcolor: env.fcolor,
            bcolor: env.bcolor,
            rect,
            base: 0,
            pitch: 0,
            sx: 0,
            sy: 0,
            ox: 0,
            oy: 0,
            src_w: 0,
            src_h: 0,
            zw: 0,
            zh: 0,
            dw: 0,
            dh: 0,
            alpha: env.alpha,
            abase: 0,
            apitch: 0,
            tri: [(0.0, 0.0); 3],
            protect: Protect::Keep,
        }
    }

    /// A triangle of `color` with vertices `tri`, drawn inside `rect` (its clipped bounding box).
    pub const fn triangle(rect: Rect, tri: [(f32, f32); 3], color: u8, protect: Protect, env: &DrawEnv) -> ImageCmd {
        let mut c = ImageCmd::new(ImageKind::Triangle, rect, env);
        c.fcolor = color;
        c.tri = tri;
        c.protect = protect;
        c
    }

    /// The command with an alpha map at `base`/`pitch` (read as described at `abase`).
    pub const fn with_alpha_map(mut self, base: u32, pitch: u32) -> ImageCmd {
        self.abase = base;
        self.apitch = pitch;
        self
    }

    /// A fill of `rect` with `color` under `env`'s pipeline.
    pub const fn fill(rect: Rect, color: u8, env: &DrawEnv) -> ImageCmd {
        let mut c = ImageCmd::new(ImageKind::Fill, rect, env);
        c.fcolor = color;
        c
    }

    /// A blit into `rect` from the eight-bit bitmap at `base`/`pitch`, `rect`'s top-left reading (sx, sy).
    pub const fn blit(rect: Rect, base: u32, pitch: u32, sx: i32, sy: i32, env: &DrawEnv) -> ImageCmd {
        let mut c = ImageCmd::new(ImageKind::Blit, rect, env);
        c.base = base;
        c.pitch = pitch;
        c.sx = sx;
        c.sy = sy;
        c
    }

    /// A one-bit expansion into `rect`, `rect`'s top-left reading bit (sx, sy).
    pub const fn expand(rect: Rect, base: u32, pitch: u32, sx: i32, sy: i32, env: &DrawEnv) -> ImageCmd {
        let mut c = ImageCmd::blit(rect, base, pitch, sx, sy, env);
        c.kind = ImageKind::Expand;
        c
    }

    /// The GPU layout: kind | flags << 8 | alpha << 16; fcolor | bcolor << 16 (palette columns); rect
    /// x | y << 16; w | h << 16; base; pitch; sx; sy; abase; apitch; ox; oy; src_w | src_h << 16;
    /// zw | zh << 16; dw | dh << 16; 0. A triangle's last six words are its vertices' f32 bits: x0; y0; x1;
    /// y1; x2; y2.
    pub fn words(&self) -> [u32; CMD_WORDS] {
        let flags = if self.transparent { FLAG_TRANSPARENT } else { 0 } | if self.ppop == Ppop::Blend { FLAG_BLEND } else { 0 };
        let mut w = self.plain_words(flags);
        if self.kind == ImageKind::Triangle {
            for (i, v) in self.tri.iter().enumerate() {
                (w[10 + i * 2], w[11 + i * 2]) = (v.0.to_bits(), v.1.to_bits());
            }
        }
        w
    }

    fn plain_words(&self, flags: u32) -> [u32; CMD_WORDS] {
        [
            self.kind as u32 | flags << 8 | (self.alpha as u32) << 16,
            self.fcolor as u32 | (self.bcolor as u32) << 16,
            self.rect.x as u32 | (self.rect.y as u32) << 16,
            self.rect.w | self.rect.h << 16,
            self.base,
            self.pitch,
            self.sx as u32,
            self.sy as u32,
            self.abase,
            self.apitch,
            self.ox as u32,
            self.oy as u32,
            self.src_w | self.src_h << 16,
            self.zw | self.zh << 16,
            self.dw | self.dh << 16,
            0,
        ]
    }
}

/// The source position a zoom reads for destination (x, y): `fx = (x - ox) * zw / dw + sx` (likewise y),
/// skipped (`None`) when it falls outside the source bitmap (`card.frag` does the same). 32-bit
/// arithmetic: `x - ox < dw <= MAX_EXTENT` and `zw <= MAX_EXTENT`.
pub fn zoom_source(c: &ImageCmd, x: i32, y: i32) -> Option<(u32, u32)> {
    let fx = ((x - c.ox) as u32 * c.zw / c.dw) as i32 + c.sx;
    let fy = ((y - c.oy) as u32 * c.zh / c.dh) as i32 + c.sy;
    (fx >= 0 && fy >= 0 && (fx as u32) < c.src_w && (fy as u32) < c.src_h).then_some((fx as u32, fy as u32))
}

/// The edge function of the edge from `a` to `b` at `q`: positive with `q` on its right (in image
/// coordinates, y down). Both triangles sharing an edge evaluate it with its endpoints in the same
/// order (the lower first, then the leftmost), so they get exactly opposite values and the edge is
/// watertight. Returns the value for `a` to `b` and whether the edge was taken reversed.
#[inline(always)]
pub(crate) fn edge(a: (f32, f32), b: (f32, f32), q: (f32, f32)) -> f32 {
    let flip = (b.1, b.0) < (a.1, a.0);
    let (p, r) = if flip { (b, a) } else { (a, b) };
    let e = (r.0 - p.0) * (q.1 - p.1) - (r.1 - p.1) * (q.0 - p.0);
    if flip { -e } else { e }
}

/// Whether a triangle covers image pixel (x, y): its centre (x + 0.5, y + 0.5) lies inside, or on an
/// edge the triangle lies to the right of (a left edge) or below (a top edge): H.A.V.O.C.'s spans, left
/// and top inclusive, right and bottom exclusive, so triangles sharing an edge cover each pixel once.
/// Either winding draws; a triangle without area draws nothing. `card.frag` computes the same f32 edge
/// functions, without fused operations.
pub fn triangle_covers(tri: &[(f32, f32); 3], x: i32, y: i32) -> bool {
    let [a, b, c] = *tri;
    let area = edge(a, b, c);
    if area == 0.0 || area.is_nan() {
        return false;
    }
    let sign = area.signum();
    let q = (x as f32 + 0.5, y as f32 + 0.5);
    [(a, b), (b, c), (c, a)].iter().all(|&(p, r)| {
        let e = edge(p, r, q) * sign;
        let (dx, dy) = ((r.0 - p.0) * sign, (r.1 - p.1) * sign);
        e > 0.0 || (e == 0.0 && (dy < 0.0 || (dy == 0.0 && dx > 0.0)))
    })
}

/// What an overlay command draws (the codes of the matching `ImageKind`s).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum OverlayKind {
    Fill = 0,
    /// A one-bit bitmap: 1 bits take the colour, 0 bits leave the picture alone.
    Expand = 2,
}

/// One overlay command (scan-pixel coordinates, clipped to the screen, never empty).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OverlayCmd {
    pub kind: OverlayKind,
    /// The overlay colour, 1..=3.
    pub value: u8,
    pub rect: Rect,
    pub base: u32,
    pub pitch: u32,
    /// The source bit of `rect`'s top-left.
    pub sx: u32,
    pub sy: u32,
}

impl OverlayCmd {
    /// A fill of `rect` with overlay colour `value` (1..=3).
    pub const fn fill(rect: Rect, value: u8) -> OverlayCmd { OverlayCmd { kind: OverlayKind::Fill, value, rect, base: 0, pitch: 0, sx: 0, sy: 0 } }

    /// The GPU layout of `ImageCmd::words`: a transparent fill or expansion in scan pixels whose colour is
    /// the overlay's palette column.
    pub fn words(&self) -> [u32; CMD_WORDS] {
        let mut w = [0u32; CMD_WORDS];
        w[0] = self.kind as u32 | (FLAG_TRANSPARENT | FLAG_SCAN) << 8 | 255 << 16;
        w[1] = OVERLAY_COLUMN + self.value as u32;
        w[2] = self.rect.x as u32 | (self.rect.y as u32) << 16;
        w[3] = self.rect.w | self.rect.h << 16;
        (w[4], w[5], w[6], w[7]) = (self.base, self.pitch, self.sx, self.sy);
        w
    }
}

/// Bytes the presenter copies into the bitmap store at `base` before the frame's commands are drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upload {
    pub base: u32,
    pub bytes: Vec<u8>,
}

/// One frame for the presenter: a complete picture. The frame starts as palette entry 0 everywhere; the
/// image commands draw in order, then the overlay commands over them.
#[derive(Clone, Debug)]
pub struct Frame {
    /// The card's frame number from 1: applied once, presenting a frame again only repeats its picture.
    pub serial: u64,
    /// The serial of the card's previous frame (0 for the first): the presenter must have applied it, or
    /// the bitmap store would miss its uploads.
    pub previous: u64,
    pub mode: Mode,
    /// The palette every command of the frame is drawn in, and the overlay's three colours.
    pub palette: [[u8; 3]; PALETTE_SIZE],
    pub overlay_palette: [[u8; 3]; OVERLAY_COLOURS],
    pub image_cmds: Vec<ImageCmd>,
    pub overlay_cmds: Vec<OverlayCmd>,
    pub uploads: Vec<Upload>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env() -> DrawEnv {
        DrawEnv { ppop: Ppop::Replace, transparent: false, clip: Rect::new(0, 0, 1024, 1024), origin: (0, 0), fcolor: 1, bcolor: 0, alpha: 255 }
    }

    #[test]
    fn commands_encode_to_their_words() {
        let mut e = env();
        e.transparent = true;
        e.bcolor = 6;
        let c = ImageCmd::expand(Rect::new(3, 4, 5, 6), 0x1234, 2, 7, 8, &e);
        let w = c.words();
        assert_eq!(&w[..8], &[2 | FLAG_TRANSPARENT << 8 | 255 << 16, 1 | 6 << 16, 3 | 4 << 16, 5 | 6 << 16, 0x1234, 2, 7, 8]);
        e.ppop = Ppop::Blend;
        e.alpha = 0x80;
        let b = ImageCmd::fill(Rect::new(0, 0, 1, 1), 9, &e).with_alpha_map(0x4000, 12);
        assert_eq!((b.words()[0], &b.words()[8..10]), ((FLAG_TRANSPARENT | FLAG_BLEND) << 8 | 0x80 << 16, &[0x4000, 12][..]));
        let o = OverlayCmd { kind: OverlayKind::Expand, value: 3, rect: Rect::new(1, 2, 3, 4), base: 9, pitch: 1, sx: 5, sy: 6 };
        assert_eq!(&o.words()[..8], &[2 | (FLAG_TRANSPARENT | FLAG_SCAN) << 8 | 255 << 16, 258, 1 | 2 << 16, 3 | 4 << 16, 9, 1, 5, 6]);
        assert_eq!(OverlayCmd::fill(Rect::new(0, 0, 2, 2), 1).words()[1], 256, "overlay colour 1 is the first column after the palette");
    }
}
