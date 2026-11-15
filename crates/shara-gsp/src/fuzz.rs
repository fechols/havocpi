//! Random command streams for the presenter's tests (`shara-crt`): every operation and drawing
//! environment, deterministic from a seed, so a GPU's frames can be compared with the reference picture
//! of the same commands.
use alloc::vec::Vec;

use crate::{Bitmap1, Bitmap8, Bitmap8A, Gsp, PALETTE_SIZE, Ppop, Rect};

/// xorshift32.
pub struct Rng(pub u32);

impl Rng {
    pub fn next_u32(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }
    pub fn below(&mut self, n: u32) -> u32 { self.next_u32() % n }
    pub fn range(&mut self, lo: i32, hi: i32) -> i32 { lo + self.below((hi - lo + 1) as u32) as i32 }
}

/// `n` random operations over every command kind and drawing environment, with bitmaps from `bm8`, `bm1`
/// and `soft` (each non-empty). With `blends` some of them blend (random alphas, with and without alpha
/// maps); without, every draw replaces, so the picture is exact on every GPU.
pub fn scribble(g: &mut Gsp, rng: &mut Rng, bm8: &[Bitmap8], bm1: &[Bitmap1], soft: &[Bitmap8A], n: u32, blends: bool) {
    let font = g.system_font();
    for _ in 0..n {
        if rng.below(6) == 0 {
            g.env.transparent = rng.below(2) == 0;
            g.env.fcolor = rng.next_u32() as u8;
            g.env.bcolor = if rng.below(2) == 0 { 0 } else { rng.next_u32() as u8 };
        }
        if blends && rng.below(3) == 0 {
            g.env.ppop = if rng.below(2) == 0 { Ppop::Blend } else { Ppop::Replace };
            g.env.alpha = match rng.below(5) {
                0 => 0,
                1 => 255,
                _ => rng.next_u32() as u8,
            };
        }
        if rng.below(10) == 0 {
            g.env.origin = (rng.range(-40, 40), rng.range(-40, 40));
            g.env.clip = Rect::new(rng.range(-20, 300), rng.range(-20, 300), rng.below(400), rng.below(400));
        }
        if rng.below(30) == 0 {
            let i = rng.below(PALETTE_SIZE as u32) as u8;
            g.set_palet_entry(i, [rng.next_u32() as u8, rng.next_u32() as u8, rng.next_u32() as u8]);
        }
        let (x, y) = (rng.range(-30, 330), rng.range(-30, 330));
        let s = soft[rng.below(soft.len() as u32) as usize];
        let (sx, sy, w, h) = (rng.range(-5, 10), rng.range(-5, 10), rng.below(40), rng.below(40));
        match rng.below(13) {
            0 => g.fill_rect_color(Rect::new(x, y, rng.below(90), rng.below(90)), rng.next_u32() as u8),
            1 | 2 => g.bitblt(bm8[rng.below(bm8.len() as u32) as usize], sx, sy, w, h, x, y),
            3 => g.expand_blit(bm1[rng.below(bm1.len() as u32) as usize], sx, sy, w, h, x, y),
            4 => {
                let b = bm8[rng.below(bm8.len() as u32) as usize];
                let src = Rect::new(rng.range(-4, 8), rng.range(-4, 8), rng.below(20), rng.below(20));
                g.zoom_rect(b, src, Rect::new(x, y, rng.below(70), rng.below(70)));
            }
            5 => g.draw_point(x, y),
            6 => {
                g.text_out(&font, x, y, "HEAVENS 7");
            }
            7 => g.bitblt_alpha(s, sx, sy, w, h, x, y),
            8 => g.fill_alpha(s.alpha(), sx, sy, w, h, x, y, rng.next_u32() as u8),
            9 => {
                let src = Rect::new(rng.range(-4, 8), rng.range(-4, 8), rng.below(20), rng.below(20));
                g.zoom_rect_alpha(s, src, Rect::new(x, y, rng.below(70), rng.below(70)));
            }
            10 => {
                let r = Rect::new(rng.range(-30, 650), rng.range(-30, 490), rng.below(120), rng.below(60));
                if rng.below(2) == 0 {
                    g.overlay_fill(r, rng.below(4) as u8);
                } else {
                    g.overlay_text(&font, r.x, r.y, "HUD", rng.below(4) as u8);
                }
            }
            11 => {
                let b = bm1[rng.below(bm1.len() as u32) as usize];
                g.overlay_expand(b, sx, sy, w, h, rng.range(-30, 650), rng.range(-30, 490), rng.below(4) as u8);
            }
            _ => g.fill_rect_color(Rect::new(x, y, rng.below(20), rng.below(20)), 0),
        }
    }
}

/// Loads one random eight-bit bitmap (a quarter of its pixels the key colour), one random one-bit bitmap
/// and one random soft bitmap (a quarter of its alpha map 0 or 255) into the card's store.
pub fn load_random(g: &mut Gsp, rng: &mut Rng, bm8: &mut Vec<Bitmap8>, bm1: &mut Vec<Bitmap1>, soft: &mut Vec<Bitmap8A>) {
    let (w, h) = (1 + rng.below(24), 1 + rng.below(24));
    let pitch = w + rng.below(3);
    let bytes: Vec<u8> = (0..pitch * h).map(|_| if rng.below(4) == 0 { 0 } else { rng.next_u32() as u8 }).collect();
    bm8.push(g.load_bitmap8(&bytes, pitch, w, h));
    let (w1, h1) = (1 + rng.below(30), 1 + rng.below(20));
    let pitch1 = w1.div_ceil(8) + rng.below(2);
    let bits: Vec<u8> = (0..pitch1 * h1).map(|_| rng.next_u32() as u8).collect();
    bm1.push(g.load_bitmap1(&bits, pitch1, w1, h1));
    let (w, h) = (1 + rng.below(24), 1 + rng.below(24));
    let pitch = w + rng.below(3);
    let colour: Vec<u8> = (0..pitch * h).map(|_| if rng.below(4) == 0 { 0 } else { rng.next_u32() as u8 }).collect();
    let alpha: Vec<u8> = (0..pitch * h).map(|_| if rng.below(4) == 0 { [0, 255][rng.below(2) as usize] } else { rng.next_u32() as u8 }).collect();
    soft.push(g.load_bitmap8a(&colour, &alpha, pitch, w, h));
}
