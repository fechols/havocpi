//! The graphics output operations on the image: TIGA's `fill_rect`, `draw_point`, `bitblt` (eight-bit
//! copy and one-bit colour expansion), `zoom_rect` and `text_out`. Each one clips here (the drawing
//! origin, the clip window, the coordinate space, a source's own bounds) and records one command per drawn
//! rectangle (`op::ImageCmd`) with the pipeline as it stands; the presenter draws it.
//!
//! The `_alpha` variants are the card's invented soft-edged drawing (docs/a2410.md "Invented: the Blend
//! operation"): the same clipping, plus an alpha map that scales the alpha of `Ppop::Blend` per pixel.
use crate::op::{ImageCmd, ImageKind, MAX_EXTENT, Protect};
use crate::{Bitmap1, Bitmap8, Bitmap8A, Font, Gsp, Rect, VRAM_HEIGHT, VRAM_WIDTH};

impl Gsp {
    /// The destination rectangle after the origin, the clip window and the buffer bounds.
    fn clipped(&self, x: i32, y: i32, w: u32, h: u32) -> Rect {
        let r = Rect::new(x + self.env.origin.0, y + self.env.origin.1, w, h);
        r.intersect(&self.env.clip).intersect(&Rect::new(0, 0, VRAM_WIDTH as u32, VRAM_HEIGHT as u32))
    }

    /// Fills a `w` x `h` rectangle at (x, y) with the foreground colour (TIGA `fill_rect`).
    pub fn fill_rect(&mut self, w: u32, h: u32, x: i32, y: i32) {
        let color = self.env.fcolor;
        self.fill_rect_color(Rect::new(x, y, w, h), color);
    }

    /// Fills a rectangle with `color` through the pipeline.
    pub fn fill_rect_color(&mut self, r: Rect, color: u8) {
        let c = self.clipped(r.x, r.y, r.w, r.h);
        self.count(c.w * c.h);
        if !c.is_empty() {
            let env = self.env;
            self.record(ImageCmd::fill(c, color, &env));
        }
    }

    /// One pixel of the foreground colour through the pipeline (TIGA `draw_point`).
    pub fn draw_point(&mut self, x: i32, y: i32) {
        let color = self.env.fcolor;
        self.fill_rect_color(Rect::new(x, y, 1, 1), color);
    }

    /// Fills the triangle `v` with `color` (not TIGA: the A2410's `fill_polygon` kept to three vertices,
    /// with H.A.V.O.C.'s fill rule, `op::triangle_covers`). Vertices are in pixels, to any fraction;
    /// `protect` is honoured under `Ppop::Replace` only.
    pub fn fill_triangle(&mut self, v: [(f32, f32); 3], color: u8, protect: Protect) {
        if v.iter().any(|p| !p.0.is_finite() || !p.1.is_finite()) {
            return;
        }
        let (ox, oy) = self.env.origin;
        // The pixels whose centres the triangle's bounds contain, kept within reach of the clip.
        let bound = |lo: f32, hi: f32| ((lo - 0.5).ceil().max(-65_536.0) as i32, ((hi - 0.5).ceil().min(65_536.0) as i32));
        let (x0, x1) = bound(v[0].0.min(v[1].0).min(v[2].0), v[0].0.max(v[1].0).max(v[2].0));
        let (y0, y1) = bound(v[0].1.min(v[1].1).min(v[2].1), v[0].1.max(v[1].1).max(v[2].1));
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let c = self.clipped(x0, y0, (x1 - x0) as u32, (y1 - y0) as u32);
        self.count(c.w * c.h);
        if !c.is_empty() {
            let env = self.env;
            let shifted = v.map(|p| (p.0 + ox as f32, p.1 + oy as f32));
            self.record(ImageCmd::triangle(c, shifted, color, protect, &env));
        }
    }

    /// Copies a `w` x `h` array from `src` at (sx, sy) to (dx, dy) through the pipeline (TIGA `bitblt`
    /// with equal pixel sizes). Parts of the source outside its bitmap are not copied, and the matching
    /// destination pixels are left alone.
    #[allow(clippy::too_many_arguments)] // TIGA's bitblt signature: w, h, source x/y, destination x/y
    pub fn bitblt(&mut self, src: Bitmap8, sx: i32, sy: i32, w: u32, h: u32, dx: i32, dy: i32) {
        let (c, sx0, sy0) = self.clip_copy(src.w, src.h, sx, sy, w, h, dx, dy);
        self.count(c.w * c.h);
        if !c.is_empty() {
            let env = self.env;
            self.record(ImageCmd::blit(c, src.base, src.pitch, sx0, sy0, &env));
        }
    }

    /// `bitblt` of a soft-edged sprite: the colour through the pipeline, and under `Ppop::Blend` the
    /// sprite's alpha map scaling the environment's alpha per pixel (under other operations the map is
    /// not read).
    #[allow(clippy::too_many_arguments)] // TIGA's bitblt signature: w, h, source x/y, destination x/y
    pub fn bitblt_alpha(&mut self, src: Bitmap8A, sx: i32, sy: i32, w: u32, h: u32, dx: i32, dy: i32) {
        let (c, sx0, sy0) = self.clip_copy(src.w(), src.h(), sx, sy, w, h, dx, dy);
        self.count(c.w * c.h);
        if !c.is_empty() {
            let env = self.env;
            self.record(ImageCmd::blit(c, src.color.base, src.color.pitch, sx0, sy0, &env).with_alpha_map(src.alpha.base, src.alpha.pitch));
        }
    }

    /// Fills the shape of an alpha map with `color`: a `w` x `h` array of `alpha` at (sx, sy) placed at
    /// (dx, dy), clipped as `bitblt`. Under `Ppop::Blend` each pixel blends `color` at the environment's
    /// alpha scaled by the map (a soft shadow); under other operations it is a plain fill of the
    /// clipped rectangle.
    #[allow(clippy::too_many_arguments)] // TIGA's bitblt signature plus the colour
    pub fn fill_alpha(&mut self, alpha: Bitmap8, sx: i32, sy: i32, w: u32, h: u32, dx: i32, dy: i32, color: u8) {
        let (c, sx0, sy0) = self.clip_copy(alpha.w, alpha.h, sx, sy, w, h, dx, dy);
        self.count(c.w * c.h);
        if !c.is_empty() {
            let env = self.env;
            let mut cmd = ImageCmd::fill(c, color, &env).with_alpha_map(alpha.base, alpha.pitch);
            (cmd.sx, cmd.sy) = (sx0, sy0);
            self.record(cmd);
        }
    }

    /// Clips a copy: returns the destination rectangle in buffer coordinates and the matching source
    /// top-left, after the source bitmap's bounds, the clip window and the buffer.
    #[allow(clippy::too_many_arguments)]
    fn clip_copy(&self, src_w: u32, src_h: u32, sx: i32, sy: i32, w: u32, h: u32, dx: i32, dy: i32) -> (Rect, i32, i32) {
        // Source clipping to its bitmap moves the destination by the same amount.
        let s = Rect::new(sx, sy, w, h).intersect(&Rect::new(0, 0, src_w, src_h));
        if s.is_empty() {
            return (s, 0, 0);
        }
        let d = self.clipped(dx + (s.x - sx), dy + (s.y - sy), s.w, s.h);
        if d.is_empty() {
            return (d, 0, 0);
        }
        let shift_x = d.x - (dx + (s.x - sx) + self.env.origin.0);
        let shift_y = d.y - (dy + (s.y - sy) + self.env.origin.1);
        (d, s.x + shift_x, s.y + shift_y)
    }

    /// Expands a one-bit array to colour: 1 bits become the foreground colour, 0 bits the background
    /// colour, then the pipeline applies (TIGA `bitblt` from a 1-bit bitmap). With transparency on and
    /// a background colour of 0 only the shape is drawn.
    #[allow(clippy::too_many_arguments)] // TIGA's bitblt signature: w, h, source x/y, destination x/y
    pub fn expand_blit(&mut self, src: Bitmap1, sx: i32, sy: i32, w: u32, h: u32, dx: i32, dy: i32) {
        let (c, sx0, sy0) = self.clip_copy(src.w, src.h, sx, sy, w, h, dx, dy);
        self.count(c.w * c.h);
        if !c.is_empty() {
            let env = self.env;
            self.record(ImageCmd::expand(c, src.base, src.pitch, sx0, sy0, &env));
        }
    }

    /// Stretches or shrinks `src_r` of `src` onto `dst_r` of the screen by replicating or dropping rows
    /// and columns (TIGA `zoom_rect`, `op::zoom_source`); transparency is off for the operation, the
    /// pixel op applies. Extents, and the source bitmap's sides, are at most `MAX_EXTENT`.
    pub fn zoom_rect(&mut self, src: Bitmap8, src_r: Rect, dst_r: Rect) {
        if let Some(c) = self.zoom_cmd(src, src_r, dst_r) {
            self.record(c);
        }
    }

    /// `zoom_rect` of a soft-edged sprite: under `Ppop::Blend` the alpha map is zoomed with the colour.
    pub fn zoom_rect_alpha(&mut self, src: Bitmap8A, src_r: Rect, dst_r: Rect) {
        if let Some(c) = self.zoom_cmd(src.color, src_r, dst_r) {
            self.record(c.with_alpha_map(src.alpha.base, src.alpha.pitch));
        }
    }

    fn zoom_cmd(&mut self, src: Bitmap8, src_r: Rect, dst_r: Rect) -> Option<ImageCmd> {
        if src_r.is_empty() || dst_r.is_empty() {
            self.count(0);
            return None;
        }
        assert!(src_r.w.max(src_r.h).max(dst_r.w).max(dst_r.h).max(src.w).max(src.h) <= MAX_EXTENT, "zoom extents are at most {MAX_EXTENT}");
        let d = self.clipped(dst_r.x, dst_r.y, dst_r.w, dst_r.h);
        self.count(d.w * d.h);
        if d.is_empty() {
            return None;
        }
        let mut env = self.env;
        env.transparent = false;
        let mut c = ImageCmd::blit(d, src.base, src.pitch, src_r.x, src_r.y, &env);
        c.kind = ImageKind::Zoom;
        (c.ox, c.oy) = (dst_r.x + self.env.origin.0, dst_r.y + self.env.origin.1);
        (c.src_w, c.src_h, c.zw, c.zh, c.dw, c.dh) = (src.w, src.h, src_r.w, src_r.h, dst_r.w, dst_r.h);
        Some(c)
    }

    /// Draws `text` with `font` from (x, y), each glyph through `expand_blit`; returns the x after the
    /// last glyph (TIGA `text_out`). Lower-case letters use the upper-case glyphs when the font has none.
    pub fn text_out(&mut self, font: &Font, x: i32, y: i32, text: &str) -> i32 {
        let mut cx = x;
        for ch in text.chars() {
            if let Some(glyph) = font.glyph(ch) {
                self.expand_blit(glyph, 0, 0, font.cell_w as u32, font.cell_h as u32, cx, y);
            }
            cx += font.cell_w as i32;
        }
        cx
    }
}

#[cfg(test)]
mod tests {
    //! What each operation records after clipping. What the commands then do to pixels is tested on the
    //! GPU (`shara-crt`: `the_card_draws_as_tiga_says` and the fuzz).
    use super::*;
    use crate::op::zoom_source;
    use crate::{Mode, Ppop};

    fn card() -> Gsp {
        let mut g = Gsp::new(Mode::VGA_WIDE);
        g.take_frame();
        g
    }

    #[test]
    fn fills_respect_the_clip_window_and_the_origin() {
        let mut g = card();
        g.env.clip = Rect::new(10, 10, 20, 20);
        g.env.origin = (5, 5);
        g.env.fcolor = 7;
        g.fill_rect(100, 100, 0, 0);
        g.fill_rect(5, 5, -20, -20);
        assert_eq!(g.stats().pixels, 400);
        assert_eq!(g.stats().ops, 2, "an operation outside the clip window counts but records nothing");
        let f = g.take_frame();
        assert_eq!(f.image_cmds.len(), 1);
        let c = f.image_cmds[0];
        assert_eq!((c.kind, c.rect, c.fcolor, c.ppop, c.transparent), (ImageKind::Fill, Rect::new(10, 10, 20, 20), 7, Ppop::Replace, false));
        g.draw_point(6, 6);
        assert_eq!(g.take_frame().image_cmds[0].rect, Rect::new(11, 11, 1, 1), "a point is a one-pixel fill");
    }

    #[test]
    fn triangles_record_their_clipped_bounds_and_follow_the_span_rule() {
        use crate::op::{edge, triangle_covers};
        let mut g = card();
        g.env.origin = (10, 20);
        g.env.clip = Rect::new(10, 20, 160, 200);
        g.fill_triangle([(-5.0, 0.0), (8.0, 0.0), (0.0, 6.0)], 3, Protect::Set);
        g.fill_triangle([(0.0, 0.0), (4.0, 0.0), (2.0, 0.25)], 3, Protect::Keep);
        let f = g.take_frame();
        assert_eq!(f.image_cmds.len(), 1, "a triangle no row centre crosses records nothing");
        let c = f.image_cmds[0];
        assert_eq!((c.kind, c.rect, c.fcolor, c.protect), (ImageKind::Triangle, Rect::new(10, 20, 8, 6), 3, Protect::Set));
        assert_eq!(c.tri, [(5.0, 20.0), (18.0, 20.0), (10.0, 26.0)], "the vertices move with the origin and are not clipped");
        assert_eq!(&c.words()[10..], &[5.0f32, 20.0, 18.0, 20.0, 10.0, 26.0].map(f32::to_bits));
        // A right triangle (0,0) (4,0) (0,4): row y's right edge is at 3.5 - y, and a centre on it is outside.
        let t = [(0.0, 0.0), (4.0, 0.0), (0.0, 4.0)];
        let row = |t: &[(f32, f32); 3], y: i32| (-1..5).filter(|&x| triangle_covers(t, x, y)).collect::<Vec<i32>>();
        assert_eq!((row(&t, 0), row(&t, 1), row(&t, 2), row(&t, 3), row(&t, 4)), (vec![0, 1, 2], vec![0, 1], vec![0], vec![], vec![]));
        assert!(!triangle_covers(&t, -1, 0) && !triangle_covers(&t, 0, -1));
        // A centre on a horizontal edge belongs to the triangle below it: (0.5, 0.5) to (3.5, 2.5).
        let top = [(0.5, 0.5), (3.5, 0.5), (0.5, 2.5)];
        assert_eq!(row(&top, 0), vec![0, 1, 2], "the top edge is inside");
        let bottom = [(0.5, 0.5), (3.5, 2.5), (0.5, 2.5)];
        assert_eq!(row(&bottom, 2), Vec::<i32>::new(), "the bottom edge is outside");
        // A sub-pixel shift moves the coverage: the same triangle a third of a pixel to the right.
        let shifted = [(0.34, 0.0), (4.34, 0.0), (0.34, 4.0)];
        assert_eq!(row(&shifted, 0), vec![0, 1, 2, 3]);
        // Triangles sharing an edge cover every pixel once, in either winding and at any slope.
        let mut seed = 0x1234_5678u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1 << 24) as f32 * 24.0 - 4.0
        };
        for _ in 0..200 {
            let (p, q, r, s) = ((next(), next()), (next(), next()), (next(), next()), (next(), next()));
            let (one, two) = ([p, q, r], [q, p, s]);
            let opposite = (edge(p, q, r) > 0.0) != (edge(p, q, s) > 0.0);
            for y in -4..20 {
                for x in -4..20 {
                    let (a, b) = (triangle_covers(&one, x, y), triangle_covers(&two, x, y));
                    if opposite {
                        assert!(!(a && b), "({x}, {y}) is covered twice by {one:?} and {two:?}");
                    }
                    assert_eq!(a, triangle_covers(&[one[0], one[2], one[1]], x, y));
                }
            }
        }
        let (lower, upper) = ([(0.0, 0.0), (4.0, 4.0), (0.0, 4.0)], [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0)]);
        for y in 0..4 {
            for x in 0..4 {
                assert!(triangle_covers(&lower, x, y) != triangle_covers(&upper, x, y), "({x}, {y}) belongs to exactly one half");
            }
        }
    }

    #[test]
    fn blits_record_the_source_and_the_pipeline_as_it_stands() {
        let mut g = card();
        let sprite = g.load_bitmap8(&[0u8, 1, 2, 0, 0x20, 0, 0, 3], 8, 8, 1);
        g.env.transparent = true;
        g.env.ppop = Ppop::Blend;
        g.env.alpha = 77;
        g.bitblt(sprite, 0, 0, 8, 1, 4, 2);
        (g.env.ppop, g.env.alpha) = (Ppop::Replace, 255);
        let c = g.take_frame().image_cmds[0];
        assert_eq!((c.kind, c.rect, c.base, c.pitch, c.sx, c.sy), (ImageKind::Blit, Rect::new(4, 2, 8, 1), sprite.base, 8, 0, 0));
        assert_eq!((c.ppop, c.transparent, c.alpha), (Ppop::Blend, true, 77), "the environment at the call, not after");
    }

    #[test]
    fn copies_clip_the_source_and_shift_the_destination_together() {
        let mut g = card();
        let src: Vec<u8> = (1..=16).collect();
        let bm = g.load_bitmap8(&src, 4, 4, 4);
        // Ask for a 6x6 array at (-1, -1): only the bitmap's 4x4 exists, placed at (10+1, 10+1).
        g.bitblt(bm, -1, -1, 6, 6, 10, 10);
        // Clipped at the left edge of the buffer: destination columns < 0 vanish, the source shifts too.
        g.bitblt(bm, 0, 0, 4, 4, -2, 20);
        let f = g.take_frame();
        assert_eq!((f.image_cmds[0].rect, f.image_cmds[0].sx, f.image_cmds[0].sy), (Rect::new(11, 11, 4, 4), 0, 0));
        assert_eq!((f.image_cmds[1].rect, f.image_cmds[1].sx, f.image_cmds[1].sy), (Rect::new(0, 20, 2, 4), 2, 0));
    }

    #[test]
    fn expansion_and_text_record_their_colours_and_glyphs() {
        let mut g = card();
        let bits = g.load_bitmap1(&[0b1010_0000u8], 1, 3, 1);
        g.env.fcolor = 5;
        g.env.bcolor = 2;
        g.expand_blit(bits, 0, 0, 3, 1, 0, 0);
        let font = g.system_font();
        let end = g.text_out(&font, 0, 8, "A B");
        assert_eq!(end, 24);
        let f = g.take_frame();
        assert_eq!(f.image_cmds.len(), 4, "one expansion per glyph, the space too");
        let e = f.image_cmds[0];
        assert_eq!((e.kind, e.rect, e.base, e.fcolor, e.bcolor), (ImageKind::Expand, Rect::new(0, 0, 3, 1), bits.base, 5, 2));
        let a = f.image_cmds[1];
        assert_eq!((a.rect, a.base, a.pitch), (Rect::new(0, 8, 8, 8), font.glyph('A').unwrap().base, 1));
        assert_eq!(f.image_cmds[3].rect, Rect::new(16, 8, 8, 8));
    }

    #[test]
    fn zoom_records_its_geometry_with_transparency_off() {
        let mut g = card();
        let bm = g.load_bitmap8(&[1u8, 2, 3, 4], 2, 2, 2);
        g.env.transparent = true;
        g.env.origin = (1, 0);
        g.zoom_rect(bm, Rect::new(-1, 0, 2, 2), Rect::new(0, 0, 4, 4));
        let c = g.take_frame().image_cmds[0];
        assert_eq!((c.kind, c.transparent, c.rect, (c.ox, c.oy)), (ImageKind::Zoom, false, Rect::new(1, 0, 4, 4), (1, 0)));
        assert_eq!((c.src_w, c.src_h, c.zw, c.zh, c.dw, c.dh, c.sx), (2, 2, 2, 2, 4, 4, -1));
        // Destination columns 1..5 read source columns -1, -1, 0, 0: the first two are skipped.
        let columns: Vec<Option<u32>> = (1..5).map(|x| zoom_source(&c, x, 0).map(|p| p.0)).collect();
        assert_eq!(columns, [None, None, Some(0), Some(0)]);
        assert_eq!(zoom_source(&c, 4, 3), Some((0, 1)));
    }

    #[test]
    fn soft_edged_draws_record_their_alpha_maps_and_the_blend_state() {
        let mut g = card();
        let sprite = g.load_bitmap8a(&[1u8, 2, 3, 4], &[0u8, 85, 170, 255], 2, 2, 2);
        g.env.ppop = Ppop::Blend;
        g.env.alpha = 200;
        g.bitblt_alpha(sprite, -1, 0, 3, 2, 5, 5);
        g.fill_alpha(sprite.alpha, 1, 0, 4, 4, 0, 0, 9);
        g.zoom_rect_alpha(sprite, Rect::new(0, 0, 2, 2), Rect::new(0, 10, 4, 4));
        g.env.alpha = 0;
        let f = g.take_frame();
        let (b, s, z) = (f.image_cmds[0], f.image_cmds[1], f.image_cmds[2]);
        assert_eq!((b.kind, b.rect, b.base, b.sx, b.abase, b.apitch), (ImageKind::Blit, Rect::new(6, 5, 2, 2), sprite.color.base, 0, sprite.alpha.base, 2));
        assert_eq!((b.ppop, b.alpha), (Ppop::Blend, 200), "the environment at the call");
        assert_eq!((s.kind, s.rect, s.fcolor, (s.sx, s.sy), s.abase), (ImageKind::Fill, Rect::new(0, 0, 1, 2), 9, (1, 0), sprite.alpha.base), "the shadow is clipped to its map");
        assert_eq!((z.kind, z.abase, z.apitch, z.dw), (ImageKind::Zoom, sprite.alpha.base, 2, 4));
        let plain = { g.bitblt(sprite.color, 0, 0, 2, 2, 0, 0); g.take_frame().image_cmds[0] };
        assert_eq!((plain.abase, plain.alpha), (0, 0), "no map on a plain blit");
    }
}
