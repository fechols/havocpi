//! The overlay: three colours of its own (`Gsp::set_overlay_lut`) drawn over the image at the scan clock
//! (1:1 pixels, `Mode::overlay_width` x `Mode::height`), in screen space: the HUD, dialogue text and the
//! menu cursor live here, twice as sharp across as the wide image pixels. It descends from the A2410's two
//! overlay bitplanes (A2410 overview, figures 3 and 4). Like the image it is drawn anew each frame:
//! operations clip to the screen and record `op::OverlayCmd`s, which the presenter draws after the frame's
//! image commands.
use crate::op::{OverlayCmd, OverlayKind};
use crate::{Bitmap1, Font, Gsp, Rect};

impl Gsp {
    /// Fills a rectangle of the screen with overlay colour `value` (1..=3; 0 draws nothing).
    pub fn overlay_fill(&mut self, r: Rect, value: u8) {
        let c = r.intersect(&self.overlay_bounds());
        if value & 3 == 0 || c.is_empty() {
            return;
        }
        self.record_overlay(OverlayCmd::fill(c, value & 3));
        self.stats.overlay_pixels += c.w * c.h;
    }

    /// Expands a one-bit array onto the screen at (dx, dy): 1 bits take overlay colour `value` (1..=3; 0
    /// draws nothing), 0 bits leave the picture alone.
    #[allow(clippy::too_many_arguments)]
    pub fn overlay_expand(&mut self, src: Bitmap1, sx: i32, sy: i32, w: u32, h: u32, dx: i32, dy: i32, value: u8) {
        let s = Rect::new(sx, sy, w, h).intersect(&Rect::new(0, 0, src.w, src.h));
        if value & 3 == 0 || s.is_empty() {
            return;
        }
        let d = Rect::new(dx + (s.x - sx), dy + (s.y - sy), s.w, s.h).intersect(&self.overlay_bounds());
        if d.is_empty() {
            return;
        }
        let (ox, oy) = ((s.x + (d.x - (dx + (s.x - sx)))) as u32, (s.y + (d.y - (dy + (s.y - sy)))) as u32);
        // The source's top-left byte is folded into the base, so the command's bit position is under 8
        // however wide the bitmap is.
        let base = src.base + oy * src.pitch + ox / 8;
        self.record_overlay(OverlayCmd { kind: OverlayKind::Expand, value: value & 3, rect: d, base, pitch: src.pitch, sx: ox % 8, sy: 0 });
        self.stats.overlay_pixels += d.w * d.h;
    }

    /// Draws `text` on the overlay with `font` in colour `value` (1..=3); returns the x after the last
    /// glyph.
    pub fn overlay_text(&mut self, font: &Font, x: i32, y: i32, text: &str, value: u8) -> i32 {
        let mut cx = x;
        for ch in text.chars() {
            if let Some(glyph) = font.glyph(ch) {
                self.overlay_expand(glyph, 0, 0, font.cell_w as u32, font.cell_h as u32, cx, y, value);
            }
            cx += font.cell_w as i32;
        }
        cx
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Mode;

    #[test]
    fn overlay_operations_record_clipped_commands() {
        let mut g = Gsp::new(Mode::VGA_WIDE);
        g.take_frame();
        g.overlay_fill(Rect::new(-4, 0, 8, 1), 7);
        g.overlay_fill(Rect::new(0, 0, 8, 1), 0);
        let bm = g.load_bitmap1(&[0b1010_0000u8], 1, 4, 1);
        g.overlay_expand(bm, 0, 0, 4, 1, 638, 2, 2);
        g.overlay_expand(bm, 0, 0, 4, 1, 700, 2, 2);
        let f = g.take_frame();
        assert_eq!(f.overlay_cmds.len(), 2, "colour 0 and the expansion off screen record nothing");
        let (fill, bits) = (f.overlay_cmds[0], f.overlay_cmds[1]);
        assert_eq!((fill.kind, fill.rect, fill.value), (OverlayKind::Fill, Rect::new(0, 0, 4, 1), 3), "values are two bits");
        assert_eq!((bits.kind, bits.rect, bits.base, bits.sx, bits.value), (OverlayKind::Expand, Rect::new(638, 2, 2, 1), bm.base, 0, 2));
        assert_eq!(g.stats().overlay_pixels, 4 + 2);
    }

    #[test]
    fn a_wide_source_folds_its_origin_into_the_base() {
        let mut g = Gsp::new(Mode::VGA_WIDE);
        g.take_frame();
        let (w, pitch) = (80_000u32, 10_000u32);
        let bm = g.load_bitmap1(&alloc::vec![0u8; (pitch * 3) as usize], pitch, w, 3);
        g.overlay_expand(bm, 70_003, 2, 9, 1, 10, 20, 1);
        let c = g.take_frame().overlay_cmds[0];
        assert_eq!((c.base, c.sx, c.sy, c.rect), (bm.base + 2 * pitch + 70_003 / 8, 3, 0, Rect::new(10, 20, 9, 1)));
    }

    #[test]
    fn overlay_text_is_hires_and_clipped_to_the_screen() {
        let mut g = Gsp::new(Mode::VGA_WIDE);
        g.take_frame();
        let font = g.system_font();
        let end = g.overlay_text(&font, 636, 0, "HI", 1);
        assert_eq!(end, 652);
        let f = g.take_frame();
        assert_eq!(f.overlay_cmds.len(), 1, "the H's left columns (the I is off screen)");
        assert_eq!((f.overlay_cmds[0].rect, f.overlay_cmds[0].value), (Rect::new(636, 0, 4, 8), 1));
    }
}
