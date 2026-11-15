//! The card's frame for the GPU (docs/a2410.md "The card is a GPU program"): a `shara_gsp::Frame` encoded
//! into one buffer, the instance words of every command (`shaders/card.vert` names them: image commands,
//! then overlay commands), then the palette's colours and the frame's bitmap uploads. The presenter binds
//! the words as an instance buffer and draws one quad per command, in runs that alternate between the
//! Replace and the Blend pipeline.
use shara_gsp::op::{CMD_WORDS, PALETTE_COLUMNS};
use shara_gsp::{Frame, Ppop, Protect};

/// The bitmap store is an array texture of one-byte texels: byte `a` is texel `(a % STORE_WIDTH,
/// a / STORE_WIDTH % STORE_ROWS)` of layer `a / LAYER_BYTES` (`card.frag`'s `store_byte`). 4096 is the
/// largest texture side every target offers (the Raspberry Pi's V3D among them).
pub const STORE_WIDTH: u32 = 4096;
pub const STORE_ROWS: u32 = 4096;
pub const LAYER_BYTES: u64 = STORE_WIDTH as u64 * STORE_ROWS as u64;
/// Bytes of the palette in the frame buffer: RGBA8 per column.
pub const PALETTE_BYTES: usize = PALETTE_COLUMNS * 4;

/// The card's pipelines. The frame's alpha channel is the protected bit of each pixel (`Protect`): only
/// `Set` writes it, and `Respect` blends by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Pipe {
    Replace = 0,
    Blend = 1,
    Set = 2,
    Respect = 3,
}
pub const PIPES: usize = 4;

/// Consecutive commands drawn with one pipeline: instances `first..first + count`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub first: u32,
    pub count: u32,
    pub pipe: Pipe,
}

/// A rectangle of one layer of the store and the frame-buffer offset of its bytes (rows of `w` bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StoreRegion {
    pub at: u64,
    pub layer: u32,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// A frame ready for the GPU.
pub struct Encoded {
    /// The commands' instance words, `CMD_WORDS` each.
    pub words: Vec<u32>,
    pub runs: Vec<Run>,
    /// The palette's columns as RGBA8, and where they lie in the frame buffer.
    pub palette: [u8; PALETTE_BYTES],
    pub palette_at: u64,
    /// Bitmap uploads: (store offset, offset in the frame buffer, length).
    pub uploads: Vec<(u64, u64, u64)>,
    /// Bytes of the frame buffer: the words, the palette, then the uploads (each four-byte aligned).
    pub bytes: u64,
    /// The end of the highest byte the frame uploads into the store.
    pub store_end: u64,
    /// Image and overlay commands.
    pub commands: u32,
}

/// Encodes `f`.
pub fn encode(f: &Frame) -> Encoded {
    let commands = f.image_cmds.len() + f.overlay_cmds.len();
    let mut words = Vec::with_capacity(commands * CMD_WORDS);
    let mut runs: Vec<Run> = Vec::new();
    let push = |runs: &mut Vec<Run>, at: u32, pipe: Pipe| match runs.last_mut() {
        Some(r) if r.pipe == pipe => r.count += 1,
        _ => runs.push(Run { first: at, count: 1, pipe }),
    };
    for (i, c) in f.image_cmds.iter().enumerate() {
        words.extend_from_slice(&c.words());
        let pipe = match (c.ppop, c.protect) {
            (Ppop::Blend, _) => Pipe::Blend,
            (Ppop::Replace, Protect::Keep) => Pipe::Replace,
            (Ppop::Replace, Protect::Set) => Pipe::Set,
            (Ppop::Replace, Protect::Respect) => Pipe::Respect,
        };
        push(&mut runs, i as u32, pipe);
    }
    for (i, c) in f.overlay_cmds.iter().enumerate() {
        words.extend_from_slice(&c.words());
        push(&mut runs, (f.image_cmds.len() + i) as u32, Pipe::Replace);
    }
    let mut palette = [255u8; PALETTE_BYTES];
    for (i, c) in f.palette.iter().chain(&f.overlay_palette).enumerate() {
        palette[i * 4..i * 4 + 3].copy_from_slice(c);
    }
    let palette_at = (words.len() * 4) as u64;
    let mut bytes = palette_at + PALETTE_BYTES as u64;
    let mut uploads = Vec::with_capacity(f.uploads.len());
    let mut store_end = 0;
    for u in &f.uploads {
        uploads.push((u.base as u64, bytes, u.bytes.len() as u64));
        bytes = (bytes + u.bytes.len() as u64).next_multiple_of(4);
        store_end = store_end.max(u.base as u64 + u.bytes.len() as u64);
    }
    Encoded { words, runs, palette, palette_at, uploads, bytes, store_end, commands: commands as u32 }
}

/// Copies the encoded frame and `f`'s uploads into mapped memory of at least `e.bytes` bytes.
pub fn write(e: &Encoded, f: &Frame, out: &mut [u8]) {
    for (i, word) in e.words.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
    }
    out[e.palette_at as usize..e.palette_at as usize + PALETTE_BYTES].copy_from_slice(&e.palette);
    for (u, &(_, at, len)) in f.uploads.iter().zip(&e.uploads) {
        out[at as usize..(at + len) as usize].copy_from_slice(&u.bytes);
    }
}

/// The rectangles of the store's layers that `len` bytes at store offset `base` cover, with their bytes
/// at frame-buffer offset `at`: the rest of the first row, whole rows, the start of the last row.
pub fn store_regions(base: u64, at: u64, len: u64) -> Vec<StoreRegion> {
    let (width, rows) = (STORE_WIDTH as u64, STORE_ROWS as u64);
    let mut out = Vec::new();
    let (mut a, end) = (base, base + len);
    while a < end {
        let (x, row) = (a % width, a / width);
        let (layer, y) = (row / rows, row % rows);
        let (w, h) = if x != 0 || end - a < width { ((width - x).min(end - a), 1) } else { (width, ((end - a) / width).min(rows - y)) };
        out.push(StoreRegion { at: at + (a - base), layer: layer as u32, x: x as u32, y: y as u32, w: w as u32, h: h as u32 });
        a += w * h;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use shara_gsp::{Gsp, Mode, Rect, STORE_START};

    #[test]
    fn a_frame_encodes_its_commands_runs_palette_and_uploads() {
        let mut g = Gsp::new(Mode::VGA_WIDE);
        g.set_palet_entry(7, [1, 2, 3]);
        g.set_overlay_lut([[9, 8, 7], [6, 5, 4], [3, 2, 1]]);
        g.begin_frame();
        g.fill_rect_color(Rect::new(0, 0, 20, 20), 7);
        g.env.ppop = Ppop::Blend;
        g.fill_rect_color(Rect::new(0, 0, 1, 1), 7);
        g.fill_rect_color(Rect::new(1, 0, 1, 1), 7);
        g.env.ppop = Ppop::Replace;
        g.fill_rect_color(Rect::new(2, 0, 1, 1), 7);
        g.overlay_fill(Rect::new(0, 0, 4, 4), 2);
        let f = g.take_frame();
        let e = encode(&f);
        assert_eq!((e.commands, e.words.len()), (5, 5 * CMD_WORDS));
        assert_eq!(&e.words[CMD_WORDS..2 * CMD_WORDS], &f.image_cmds[1].words()[..]);
        assert_eq!(&e.words[4 * CMD_WORDS..], &f.overlay_cmds[0].words()[..], "the overlay's commands follow the image's");
        let run = |first, count, pipe| Run { first, count, pipe };
        assert_eq!(e.runs, [run(0, 1, Pipe::Replace), run(1, 2, Pipe::Blend), run(3, 2, Pipe::Replace)], "the overlay joins the last Replace run");
        assert_eq!((&e.palette[28..32], &e.palette[257 * 4..258 * 4]), (&[1, 2, 3, 255][..], &[6, 5, 4, 255][..]), "entry 7 and overlay colour 2");
        assert_eq!(e.palette_at, 5 * CMD_WORDS as u64 * 4);
        assert_eq!(e.uploads, [(STORE_START as u64, e.palette_at + PALETTE_BYTES as u64, 512)], "the system font");
        assert_eq!(e.store_end, STORE_START as u64 + 512);
        let mut out = vec![0u8; e.bytes as usize];
        write(&e, &f, &mut out);
        assert_eq!(&out[e.uploads[0].1 as usize..][..512], &f.uploads[0].bytes[..]);
        assert_eq!(&out[e.palette_at as usize + 28..][..4], &[1, 2, 3, 255]);
    }

    #[test]
    fn uploads_split_into_rows_of_the_store() {
        let r = |at, layer, x, y, w, h| StoreRegion { at, layer, x, y, w, h };
        assert_eq!(store_regions(4, 100, 512), [r(100, 0, 4, 0, 512, 1)], "inside one row");
        assert_eq!(store_regions(4096 - 8, 0, 8 + 2 * 4096 + 12), [r(0, 0, 4088, 0, 8, 1), r(8, 0, 0, 1, 4096, 2), r(8 + 8192, 0, 0, 3, 12, 1)]);
        // Across the layer boundary: the last row of layer 0, then layer 1 from its top.
        assert_eq!(store_regions(LAYER_BYTES - 4096, 0, 3 * 4096), [r(0, 0, 0, 4095, 4096, 1), r(4096, 1, 0, 0, 4096, 2)]);
        assert!(store_regions(0, 0, 0).is_empty());
        let total: u64 = store_regions(12_345, 0, 40_000_000).iter().map(|s| s.w as u64 * s.h as u64).sum();
        assert_eq!(total, 40_000_000);
    }
}
