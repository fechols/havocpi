//! A frame for the presenter: the picture the tiers show (an RGBA image `Picture::width` x
//! `Picture::height`), drawn on the GPU as it says: cleared to a colour, then 2D quads (`Frame::under`),
//! the 3D world (`World`), then more quads (`Frame::over`).
//!
//! The world is triangles in camera space, drawn with a 32-bit depth buffer and shadowed from one sun
//! (`gpu/world.rs`): +x right, +y up, +z forward, in the game's units. A point projects to picture pixel
//! `centre + (x, -y) * scale / z`; the presenter clips at `near`.
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// The picture's size in pixels (square pixels: each one scan pixel and one line) and the rate it is
/// drawn at, which the CRT models time themselves to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// Frames per second, in thousandths.
    pub refresh_mhz: u32,
}

/// An image quads may show: `width` x `height` RGBA pixels. The presenter uploads it the first time a
/// frame shows it and keeps it while it lives; its pixels never change (make a new one instead).
#[derive(Debug)]
pub struct Image {
    id: u64,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Image {
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Arc<Image> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        assert!(width > 0 && height > 0 && rgba.len() == width as usize * height as usize * 4, "an image is width x height RGBA pixels");
        Arc::new(Image { id: NEXT.fetch_add(1, Ordering::Relaxed), width, height, rgba })
    }

    /// The image's identity: unique among every image made.
    pub fn id(&self) -> u64 { self.id }
}

/// A rectangle of the picture: `rect` (x, y, width, height in picture pixels) filled with `color`, or
/// with `image` (the part `uv` names: u0, v0, u1, v1 in 0..1) times `color`, mixed over what is drawn by
/// the colour's alpha.
#[derive(Clone, Debug)]
pub struct Quad {
    pub rect: [f32; 4],
    pub color: [u8; 4],
    pub image: Option<Arc<Image>>,
    pub uv: [f32; 4],
}

impl Quad {
    /// `rect` (x, y, width, height) filled with `color`.
    pub fn fill(rect: [f32; 4], color: [u8; 4]) -> Quad { Quad { rect, color, image: None, uv: [0.0, 0.0, 1.0, 1.0] } }

    /// The whole of `image` stretched over `rect`, times `color`.
    pub fn image(rect: [f32; 4], image: &Arc<Image>, color: [u8; 4]) -> Quad { Quad { rect, color, image: Some(image.clone()), uv: [0.0, 0.0, 1.0, 1.0] } }
}

/// One frame.
#[derive(Clone, Debug)]
pub struct Frame {
    pub picture: Picture,
    /// The colour the picture starts as.
    pub clear: [u8; 3],
    /// Quads drawn before the world (the world hides them).
    pub under: Vec<Quad>,
    pub world: Option<World>,
    /// Quads drawn over the world, in order.
    pub over: Vec<Quad>,
}

impl Frame {
    pub fn new(picture: Picture, clear: [u8; 3]) -> Frame { Frame { picture, clear, under: Vec::new(), world: None, over: Vec::new() } }
}

/// One corner of a world triangle. The three corners of a triangle carry the same normal, colour and
/// info.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct WorldVertex {
    pub pos: [f32; 3],
    /// The face's outward unit normal.
    pub normal: [f32; 3],
    /// The face's colour (alpha unused).
    pub rgba: [u8; 4],
    /// `WorldVertex::*` flags (bits 0-7) and the face's order within its model (bits 8-15: a later face
    /// of a model wins a tie in depth against an earlier one, as it did when faces were painted in
    /// order).
    pub info: u32,
}

impl WorldVertex {
    /// The face is drawn but casts no shadow and receives none (a backdrop painted on the sky).
    pub const UNSHADOWED: u32 = 1;
    /// The face casts a shadow but is not drawn (it faces away from the camera).
    pub const CAST_ONLY: u32 = 2;
    /// The face belongs to the far backdrop (mountains, planets): it casts into and receives from the
    /// backdrop's own shadow map, not the cascades.
    pub const BACKDROP: u32 = 4;

    pub const fn info(flags: u32, order: u8) -> u32 { flags | (order as u32) << 8 }
}

/// How camera space becomes the picture: picture pixels per unit of x/z and y/z, the pixel the view axis
/// passes through, and the near plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldView {
    pub scale: [f32; 2],
    pub centre: [f32; 2],
    pub near: f32,
}

/// The world of one frame.
#[derive(Clone, Debug, PartialEq)]
pub struct World {
    pub view: WorldView,
    /// Three corners a triangle, in drawing order: first `sky` triangles painted in order without depth
    /// (what is painted on the sky, far to near), then `drawn` triangles with depth and shadows, then
    /// `cast` triangles that only cast shadows; then the far backdrop's faces in the same way, `backdrop`
    /// drawn and `backdrop_cast` casting only (into the backdrop's own shadow map).
    pub vertices: Vec<WorldVertex>,
    pub sky: u32,
    pub drawn: u32,
    pub cast: u32,
    pub backdrop: u32,
    pub backdrop_cast: u32,
    /// Unit vector toward the sun, in camera space.
    pub sun: [f32; 3],
    /// What a shadowed pixel keeps of its colour.
    pub shade: f32,
    /// The farthest depth the cascaded shadows reach.
    pub shadow_far: f32,
    /// Changes whenever the backdrop's shape changes: the presenter redraws the backdrop's shadow map
    /// only then (its faces move by `backdrop_offset` alone otherwise).
    pub backdrop_version: u64,
    /// Where the backdrop's frame of reference lies in camera space this frame: the backdrop's shadow map
    /// is drawn in that frame.
    pub backdrop_offset: [f32; 3],
}

impl World {
    pub fn new(view: WorldView) -> World {
        World { view, vertices: Vec::new(), sky: 0, drawn: 0, cast: 0, backdrop: 0, backdrop_cast: 0, sun: [0.0, 1.0, 0.0], shade: 0.5, shadow_far: 4000.0, backdrop_version: 0, backdrop_offset: [0.0; 3] }
    }

    pub fn triangles(&self) -> u32 { self.sky + self.drawn + self.cast + self.backdrop + self.backdrop_cast }
}
