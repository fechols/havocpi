//! Allocation-free, flat-shaded triangle renderer for the VIC-II multicolor bitmap.
//!
//! Camera coordinates are world units, +X right, +Y up, +Z forward.
//! A face whose normal points toward the camera is front-facing. Bit 7 in a
//! band pixel marks HUD ink that must take precedence during cell quantization.
//! Bit 6 remembers coverage by terrain-protected geometry (the player and
//! selected terrestrial enemies/obstacles and the Dreadnought). Exterior terrain
//! cannot erase it; ordinary foreground still paints normally and retains the bit.

use crate::projection::project;
use crate::space_dust::SpaceDustFrame;
use crate::{GeometrySink, Vec3};

#[cfg(feature = "span-front-to-back")]
mod front;
#[cfg(test)]
mod shadow_tests;
mod sort;
mod probe;
pub use probe::PlayerPixelProbe;
#[cfg(feature = "span-buffer")]
mod spans;
#[cfg(feature = "span-buffer")]
pub use spans::SpanStats;

pub const WIDTH: usize = 160;
pub const HEIGHT: usize = 200;
pub const BAND_HEIGHT: usize = 8;
pub const BAND_PIXELS: usize = WIDTH * BAND_HEIGHT;
pub const TRIANGLE_CAPACITY: usize = 256;
pub const SCENERY_CAPACITY: usize = 96;
/// The clipping plane sits almost on the lens: a vertex is on-screen only when
/// |x| < z and |y| < 0.75 z, so geometry can be cut visibly only inside the
/// tiny z < NEAR pyramid. Passing ships leave the screen edges before they are
/// clipped.
pub const NEAR: f32 = 8.0;
pub const HUD_INK: u8 = 0x80;
pub(crate) const TERRAIN_CLEAR_INK: u8 = 0x40;
/// Staging-only: a sky layer with doubled XYZ also needs doubled camera drift.
/// Projection drops this bit; depth sorting and rasterization see normal sky.
pub(crate) const DOUBLE_SKY_DEPTH: u8 = 0x04;

/// An append-only geometry transaction, valid before sorting or rasterization.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Checkpoint {
    pub triangle_count: u16,
    pub dropped: u16,
}

#[derive(Clone, Copy, Debug)]
struct Triangle {
    x: [f32; 3],
    y: [f32; 3],
    depth: f32,
    color: u8,
    reserved: u8,
}

/// Camera-space scenery, staged before projection.
#[derive(Clone, Copy)]
struct SceneryTriangle {
    points: [Vec3; 3],
    color: u8,
    flags: u8,
}
impl SceneryTriangle {
    const EMPTY: Self = Self { points: [Vec3::ZERO; 3], color: 0, flags: 0 };
}

/// The sky parallax: a slight camera pan toward the ship moves the far
/// backdrop (STATIC_SKY faces) opposite to its movement, nearer clouds more
/// than the horizon by perspective.
#[inline(always)]
pub(crate) fn drift_sky(points: &mut [Vec3; 3], flags: u8, parallax_x: f32, parallax_y: f32) {
    if flags & crate::game::STATIC_SKY != 0 {
        let scale = if flags & DOUBLE_SKY_DEPTH != 0 { 2.0 } else { 1.0 };
        drift_points(points, parallax_x * scale, parallax_y * scale);
    }
}

#[inline(never)]
fn drift_points(points: &mut [Vec3; 3], parallax_x: f32, parallax_y: f32) {
    for point in points {
        point.x -= parallax_x;
        point.y -= parallax_y;
    }
}

pub struct SceneryStage<'a> {
    renderer: &'a mut Renderer,
    count: u8,
    shadows: Option<&'a mut crate::shadow::ShadowFrame>,
}
impl SceneryStage<'_> {
    #[inline(always)]
    pub fn count(&self) -> u8 {
        self.count
    }
}
impl GeometrySink for SceneryStage<'_> {
    #[inline(always)]
    fn shadow_enabled(&self) -> bool {
        self.shadows.is_some()
    }
    #[inline(never)]
    fn shadow_caster(&mut self, caster: crate::shadow::Caster) {
        if let Some(frame) = &mut self.shadows {
            frame.push_caster(caster);
        }
    }
    #[inline(never)]
    fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, color: u8, flags: u8) {
        if self.count as usize == SCENERY_CAPACITY {
            self.renderer.dropped = self.renderer.dropped.saturating_add(1);
            return;
        }
        self.renderer.scenery[self.count as usize] = SceneryTriangle {
            points: [a, b, c],
            color,
            flags,
        };
        self.count += 1;
    }
}

impl Triangle {
    const EMPTY: Self = Self {
        x: [0.0; 3],
        y: [0.0; 3],
        depth: 0.0,
        color: 0,
        reserved: 0,
    };
}

/// How a sorted command treats the pixels already drawn (`paint_reference_span`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coverage {
    /// Paints every pixel it covers.
    Plain,
    /// Paints every pixel it covers and protects it from later terrain: the
    /// player, selected ground actors and bosses.
    Protect,
    /// Exterior terrain and ground shadows: never paints a protected pixel.
    Terrain,
}

/// One projected, sorted triangle for a display-list renderer: corners in
/// pixels of the picture (they may lie far outside it), a palette index and
/// the coverage rule.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Command {
    pub points: [(f32, f32); 3],
    pub color: u8,
    pub coverage: Coverage,
}

pub struct Renderer {
    pub triangle_count: u16,
    pub dropped: u16,
    clear_color: u8,
    padding: u8,
    triangles: [Triangle; TRIANGLE_CAPACITY],
    scenery: [SceneryTriangle; SCENERY_CAPACITY],
}

impl Default for Renderer {
    fn default() -> Self {
        Self::new()
    }
}

impl Renderer {
    #[inline(always)]
    pub fn checkpoint(&self) -> Checkpoint {
        Checkpoint {
            triangle_count: self.triangle_count,
            dropped: self.dropped,
        }
    }

    #[inline(always)]
    pub fn rollback(&mut self, checkpoint: Checkpoint) {
        assert_eq!(self.padding, 0, "cannot roll back rasterized commands");
        assert!(checkpoint.triangle_count <= self.triangle_count);
        self.triangle_count = checkpoint.triangle_count;
        self.dropped = checkpoint.dropped;
    }

    #[inline(always)]
    pub fn remaining_commands(&self) -> u16 {
        TRIANGLE_CAPACITY as u16 - self.triangle_count
    }

    pub const fn new() -> Self {
        Self {
            triangle_count: 0,
            dropped: 0,
            clear_color: 0,
            padding: 0,
            triangles: [Triangle::EMPTY; TRIANGLE_CAPACITY],
            scenery: [SceneryTriangle::EMPTY; SCENERY_CAPACITY],
        }
    }

    pub fn begin(&mut self, clear_color: u8) {
        self.triangle_count = 0;
        self.dropped = 0;
        self.clear_color = clear_color & 15;
        self.padding = 0;
    }

    /// The frame's commands in painter's order (far to near, ground shadows
    /// last), once the scene has been finished: what `render_band` rasterizes,
    /// for a renderer that fills the triangles itself. They cover rows 8..200
    /// only; the top band belongs to the GUI.
    pub fn commands(&self) -> impl Iterator<Item = Command> + '_ {
        assert_eq!(self.padding, 0, "raster pass consumed geometry commands");
        self.triangles[..self.triangle_count as usize].iter().map(|t| Command {
            points: [(t.x[0], t.y[0]), (t.x[1], t.y[1]), (t.x[2], t.y[2])],
            color: t.color & 15,
            coverage: if t.reserved & crate::TERRAIN_CLEAR_GEOMETRY != 0 {
                Coverage::Protect
            } else if t.reserved & crate::EXTERIOR_TERRAIN != 0 {
                Coverage::Terrain
            } else {
                Coverage::Plain
            },
        })
    }

    /// The frame's clear colour: the VIC background every band starts from.
    #[inline(always)]
    pub fn clear_color(&self) -> u8 {
        self.clear_color
    }

    /// The victory overlay darkens the completed battlefield before adding
    /// its medal. Commands and the clear color are each mapped exactly once.
    #[inline(never)]
    pub fn fade_scene(&mut self, ticks: f32) {
        self.clear_color = crate::victory::fade_color(self.clear_color, ticks);
        for triangle in &mut self.triangles[..self.triangle_count as usize] {
            triangle.color = crate::victory::fade_color(triangle.color, ticks);
        }
    }

    /// Stage unprojected scenery after begin().
    #[inline(always)]
    pub fn scenery_stage(&mut self) -> SceneryStage<'_> {
        assert_eq!(self.triangle_count, 0, "stage scenery before projection");
        assert_eq!(self.padding, 0, "begin a new frame before scenery");
        SceneryStage {
            renderer: self,
            count: 0,
            shadows: None,
        }
    }

    #[inline(always)]
    pub fn scenery_stage_with_shadows<'a>(
        &'a mut self,
        frame: &'a mut crate::shadow::ShadowFrame,
    ) -> SceneryStage<'a> {
        assert_eq!(self.triangle_count, 0, "stage scenery before projection");
        assert_eq!(self.padding, 0, "begin a new frame before scenery");
        SceneryStage {
            renderer: self,
            count: 0,
            shadows: Some(frame),
        }
    }

    /// Append one flat-ground silhouette triangle through the ordinary projector.
    /// The caller owns whole-caster rollback and keeps these commands as a suffix.
    #[inline(never)]
    pub fn append_ground_shadow_triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, color: u8) {
        self.triangle(a, b, c, color, crate::EXTERIOR_TERRAIN);
    }

    /// Sort the ordinary scene, leaving solid ground silhouettes as a final layer.
    /// Their identical ink makes sorting the shadow suffix unnecessary.
    #[inline(never)]
    pub fn finish_ground_shadows(&mut self, base_count: u16) {
        assert_eq!(self.padding, 0, "begin a new frame before geometry");
        assert!(base_count <= self.triangle_count, "shadow count");
        sort::depth_sort(&mut self.triangles[..base_count as usize]);
    }

    /// Project the staged records before any foreground. Backdrop records (STATIC_SKY) receive the sky parallax here, so staging
    /// stays free of per-frame camera state.
    #[inline(never)]
    pub fn project_scenery(&mut self, count: u8, parallax_x: f32, parallax_y: f32) -> u16 {
        assert!(count as usize <= SCENERY_CAPACITY);
        assert_eq!(self.triangle_count, 0, "project scenery before foreground");
        for index in 0..count {
            let mut record = self.scenery[index as usize];
            drift_sky(&mut record.points, record.flags, parallax_x, parallax_y);
            self.triangle(
                record.points[0],
                record.points[1],
                record.points[2],
                record.color,
                record.flags,
            );
        }
        self.triangle_count
    }

    /// Restore foreground-first authoring order before the stable depth sort:
    /// the commands are rotated so the foreground comes first.
    #[inline(never)]
    pub fn scenery_last(&mut self, prefix: u16) {
        assert!(prefix <= self.triangle_count && self.triangle_count as usize <= TRIANGLE_CAPACITY);
        if prefix == 0 || prefix == self.triangle_count {
            return;
        }
        self.triangles[..self.triangle_count as usize].rotate_left(prefix as usize);
    }

    /// Stable far-to-near sort: ties retain their authored ordering.
    #[inline(never)]
    pub fn finish(&mut self) {
        assert_eq!(self.padding, 0, "begin a new frame before geometry");
        sort::depth_sort(&mut self.triangles[..self.triangle_count as usize]);
    }

    #[inline(always)]
    pub fn render_band(&self, band: u8, pixels: &mut [u8; BAND_PIXELS]) {
        self.render_band_with_ambient(band, pixels, None);
    }

    /// Host reference of the classic band: one byte per pixel, to be
    /// quantized by `pack_band`.
    #[inline(never)]
    pub fn render_band_with_ambient(
        &self,
        band: u8,
        pixels: &mut [u8; BAND_PIXELS],
        ambient: Option<&SpaceDustFrame>,
    ) {
        assert_eq!(self.padding, 0, "raster pass consumed geometry commands");
        fill_color(pixels, self.clear_color);
        if band >= 25 {
            return;
        }
        if let Some(ambient) = ambient {
            ambient.draw_band(band, pixels);
        }
        let mut coverage_seen = false;
        self.band_spans(band, |row, first, end, flags| {
            paint_reference_span(pixels, row, first, end, flags, &mut coverage_seen);
        });
    }

    /// Host reference of the cell-direct pass: the same geometry walk as
    /// `render_band_with_ambient`, painting spans into a `CellBand`.
    pub fn render_band_cells(
        &self,
        band: u8,
        cells: &mut crate::cells::CellBand,
        ambient: Option<&SpaceDustFrame>,
    ) {
        assert_eq!(self.padding, 0, "raster pass consumed geometry commands");
        cells.clear(self.clear_color);
        if band >= 25 {
            return;
        }
        if let Some(ambient) = ambient {
            ambient.draw_band(band, cells);
        }
        self.band_spans(band, |row, first, end, flags| {
            cells.geometry_span(row, first, end, flags);
        });
    }

    fn band_spans(&self, band: u8, mut paint: impl FnMut(usize, usize, usize, u8)) {
        for triangle in &self.triangles[..self.triangle_count as usize] {
            let (mut head, tail) = prepare_triangle(triangle);
            raster_rows(&mut head, &tail, band * 8, &mut paint);
        }
    }

    /// Experimental span rendering, retaining the classic band's raw colors
    /// and terrain coverage. `span-front-to-back` selects reverse ownership;
    /// `span-buffer` alone selects deferred painter-order composition.
    #[cfg(feature = "span-buffer")]
    pub fn render_band_spans(
        &self,
        band: u8,
        pixels: &mut [u8; BAND_PIXELS],
        ambient: Option<&SpaceDustFrame>,
    ) -> SpanStats {
        #[cfg(feature = "span-front-to-back")]
        {
            self.render_front_band(band, pixels, ambient)
        }
        #[cfg(not(feature = "span-front-to-back"))]
        {
            let mut spans = self.compose_band(band, ambient);
            spans.write_pixels(pixels);
            spans.stats
        }
    }

    /// Write only visible spans into cell palettes using the selected span
    /// backend. Palette slot order may differ from the painter.
    #[cfg(feature = "span-buffer")]
    pub fn render_band_span_cells(
        &self,
        band: u8,
        cells: &mut crate::cells::CellBand,
        ambient: Option<&SpaceDustFrame>,
    ) -> SpanStats {
        #[cfg(feature = "span-front-to-back")]
        {
            self.render_front_band(band, cells, ambient)
        }
        #[cfg(not(feature = "span-front-to-back"))]
        {
            let mut spans = self.compose_band(band, ambient);
            spans.write_cells(cells);
            spans.stats
        }
    }

    #[cfg(all(feature = "span-buffer", not(feature = "span-front-to-back")))]
    fn compose_band(&self, band: u8, ambient: Option<&SpaceDustFrame>) -> spans::SpanBand {
        assert_eq!(self.padding, 0, "raster pass consumed geometry commands");
        let mut spans = spans::SpanBand::new(self.clear_color);
        if band >= 25 {
            return spans;
        }
        if let Some(ambient) = ambient {
            ambient.draw_band(band, &mut spans);
        }
        self.band_spans(band, |row, first, end, flags| {
            spans.geometry_span(row, first, end, flags);
        });
        spans
    }

    #[cfg(feature = "span-front-to-back")]
    fn render_front_band(
        &self,
        band: u8,
        canvas: &mut impl front::FrontCanvas,
        ambient: Option<&SpaceDustFrame>,
    ) -> SpanStats {
        assert_eq!(self.padding, 0, "raster pass consumed geometry commands");
        let mut spans = front::FrontBand::new(self.clear_color, canvas);
        if band >= 25 {
            return spans.stats;
        }
        let triangles = &self.triangles[..self.triangle_count as usize];
        // Coverage is independent of visible ownership. Exterior terrain can
        // never survive any terrain-clear hit, before or after it in the order.
        for triangle in triangles {
            if triangle.reserved & crate::TERRAIN_CLEAR_GEOMETRY != 0 {
                let (mut head, tail) = prepare_triangle(triangle);
                    raster_rows(&mut head, &tail, band * 8, |row, first, end, _| {
                    spans.cover_span(row, first, end, canvas);
                });
            }
        }
        for triangle in triangles.iter().rev() {
            let (mut head, tail) = prepare_triangle(triangle);
            raster_rows(&mut head, &tail, band * 8, |row, first, end, flags| {
                spans.geometry_span(row, first, end, flags, canvas);
            });
        }
        spans.ambient(band, ambient, canvas);
        spans.stats
    }

    /// Consume sorted geometry into a bounded sequential raster pass. A second
    /// pass requires begin(); the borrow prevents geometry changes during a pass.
    #[inline(never)]
    pub fn raster_pass(&mut self) -> Option<RasterPass<'_>> {
        if self.padding != 0 {
            return None;
        }
        self.padding = 2;
        let mut pass = RasterPass::new(self);
        pass.prepare(None);
        Some(pass)
    }



    /// Whether one of the player's own triangles covers the point (x, y) of
    /// the picture, in pixels (a pixel's centre is at +0.5), in a picture of
    /// any size.
    pub fn player_covers(&self, px: f32, py: f32) -> bool {
        self.triangles[..self.triangle_count as usize].iter().filter(|t| t.reserved & crate::PLAYER_GEOMETRY != 0).any(|t| {
            let edge = |a: usize, b: usize| (t.x[b] - t.x[a]) * (py - t.y[a]) - (t.y[b] - t.y[a]) * (px - t.x[a]);
            let (e0, e1, e2) = (edge(0, 1), edge(1, 2), edge(2, 0));
            (e0 >= 0.0 && e1 >= 0.0 && e2 >= 0.0) || (e0 <= 0.0 && e1 <= 0.0 && e2 <= 0.0)
        })
    }

    pub fn probe_player_pixels(&self, probe: &mut PlayerPixelProbe) {
        assert_eq!(self.padding, 0);
        for triangle in &self.triangles[..self.triangle_count as usize] {
            if triangle.reserved & crate::PLAYER_GEOMETRY != 0 {
                let (head, tail) = prepare_triangle(triangle);
                probe.triangle(&head, &tail);
            }
        }
    }

    /// Project, cull and record one triangle whose corners all lie at or
    /// behind the near plane.
    #[inline(always)]
    fn emit_unclipped(&mut self, a: Vec3, b: Vec3, c: Vec3, color: u8, flags: u8) {
        self.project_triangle(a, b, c, color, flags);
    }

    #[inline(never)]
    fn project_triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, color: u8, flags: u8) {
        let mut triangle = Triangle::EMPTY;
        let (ax, ay) = project(a);
        let (bx, by) = project(b);
        let (cx, cy) = project(c);
        triangle.x = [ax, bx, cx];
        triangle.y = [ay, by, cy];
        let area = (triangle.x[1] - triangle.x[0]) * (triangle.y[2] - triangle.y[0])
            - (triangle.y[1] - triangle.y[0]) * (triangle.x[2] - triangle.x[0]);
        if area <= 0.0 {
            return;
        }
        let (width, height) = crate::projection::picture_size();
        if triangle.x.iter().all(|&x| x <= 0.0)
            || triangle.x.iter().all(|&x| x >= width)
            || triangle.y.iter().all(|&y| y <= 0.0)
            || triangle.y.iter().all(|&y| y >= height)
        {
            return;
        }
        if self.triangle_count as usize == TRIANGLE_CAPACITY {
            self.dropped = self.dropped.saturating_add(1);
            return;
        }
        triangle.depth = (a.z + b.z + c.z) / 3.0;
        triangle.color = color & 15;
        triangle.reserved = flags
            & (crate::game::STATIC_SKY | crate::TERRAIN_CLEAR_GEOMETRY | crate::EXTERIOR_TERRAIN | crate::PLAYER_GEOMETRY);
        self.triangles[self.triangle_count as usize] = triangle;
        self.triangle_count += 1;
    }
}

impl GeometrySink for Renderer {
    #[inline(always)]
    fn checkpoint(&self) -> Option<Checkpoint> {
        Some(Renderer::checkpoint(self))
    }
    #[inline(always)]
    fn rollback(&mut self, checkpoint: Checkpoint) {
        Renderer::rollback(self, checkpoint);
    }
    #[inline(always)]
    fn scenery_last(&mut self, prefix: u16) {
        Renderer::scenery_last(self, prefix);
    }
    #[inline(never)]
    fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, color: u8, flags: u8) {
        assert_eq!(self.padding, 0, "begin a new frame before geometry");
        self.triangle_reference(a, b, c, color, flags);
    }
}

impl Renderer {
    /// Near-plane classification, Sutherland–Hodgman clipping against
    /// z = NEAR and projection of the pieces.
    fn triangle_reference(&mut self, a: Vec3, b: Vec3, c: Vec3, color: u8, flags: u8) {
        if a.z >= NEAR && b.z >= NEAR && c.z >= NEAR {
            self.emit_unclipped(a, b, c, color, flags);
            return;
        }
        if a.z < NEAR && b.z < NEAR && c.z < NEAR {
            return;
        }
        // A triangle clipped against a single plane produces at most four points.
        let input = [a, b, c];
        let mut polygon = [Vec3::ZERO; 4];
        let mut len = 0;
        let mut previous = c;
        for current in input {
            if (previous.z >= NEAR) != (current.z >= NEAR) {
                polygon[len] = near_intersection(previous, current);
                len += 1;
            }
            if current.z >= NEAR {
                polygon[len] = current;
                len += 1;
            }
            previous = current;
        }
        if len < 3 {
            return;
        }
        self.emit_unclipped(polygon[0], polygon[1], polygon[2], color, flags);
        if len == 4 {
            self.emit_unclipped(polygon[0], polygon[2], polygon[3], color, flags);
        }
    }
}

#[inline(never)]
fn near_intersection(a: Vec3, b: Vec3) -> Vec3 {
    // Both owners of a shared edge must compute the same intersection, even
    // when their winding traverses that edge in opposite directions.
    let (a, b) = if a.z < b.z { (a, b) } else { (b, a) };
    let t = (NEAR - a.z) / (b.z - a.z);
    Vec3::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t, NEAR)
}

/// An edge from `a` to `b` (`a` the upper corner, the leftmost on a tie) and
/// its change of x per row, in pixels.
///
/// A row's x is measured from whichever corner is nearer that row and
/// clamped to the edge's own columns, so neither a corner far off the
/// picture nor a nearly horizontal edge (a huge step) costs precision. It is
/// computed from the edge's corners and the row alone, so every path through
/// the raster (and every triangle sharing the edge) gets exactly the same x.
#[derive(Clone, Copy, Debug, PartialEq)]
struct RasterEdge {
    ax: f32,
    ay: f32,
    bx: f32,
    by: f32,
    step: f32,
}
impl RasterEdge {
    const EMPTY: Self = Self { ax: 0.0, ay: 0.0, bx: 0.0, by: 0.0, step: 0.0 };

    /// The edge's x at the centre of pixel row `row`.
    #[inline(always)]
    fn x(&self, row: u8) -> f32 {
        let centre = f32::from(row) + 0.5;
        let x = if centre - self.ay <= self.by - centre {
            self.ax + (centre - self.ay) * self.step
        } else {
            self.bx + (centre - self.by) * self.step
        };
        x.clamp(self.ax.min(self.bx), self.ax.max(self.bx))
    }
}

/// A triangle's long edge and upper short edge.
#[derive(Clone, Copy, Debug, PartialEq)]
struct RasterHead {
    long: RasterEdge,
    short: RasterEdge,
}
impl RasterHead {
    const EMPTY: Self = Self { long: RasterEdge::EMPTY, short: RasterEdge::EMPTY };
}

/// The rest of a prepared triangle: its lower short edge (as `RasterHead`'s)
/// and the rows where it starts, turns and ends (the first rows whose centres
/// lie inside).
#[derive(Clone, Copy, Debug, PartialEq)]
struct RasterTail {
    lower: RasterEdge,
    top: u8,
    middle: u8,
    bottom: u8,
    color_flags: u8,
}
impl RasterTail {
    const EMPTY: Self = Self {
        lower: RasterEdge::EMPTY,
        top: 0,
        middle: 0,
        bottom: 0,
        color_flags: 0,
    };
}

/// A sequential raster pass over the sorted commands: every edge is prepared
/// once and advanced band by band.
pub struct RasterPass<'a> {
    renderer: &'a mut Renderer,
    next_band: u8,
    heads: [RasterHead; TRIANGLE_CAPACITY],
    tails: [RasterTail; TRIANGLE_CAPACITY],
    masks: [[u8; 32]; 25],
    #[cfg(feature = "span-buffer")]
    span_stats: SpanStats,
}
impl<'a> RasterPass<'a> {
    #[inline(always)]
    fn new(renderer: &'a mut Renderer) -> Self {
        Self {
            renderer,
            next_band: 0,
            heads: [RasterHead::EMPTY; TRIANGLE_CAPACITY],
            tails: [RasterTail::EMPTY; TRIANGLE_CAPACITY],
            masks: [[0; 32]; 25],
            #[cfg(feature = "span-buffer")]
            span_stats: SpanStats::default(),
        }
    }

    #[inline(never)]
    fn prepare(&mut self, mut probe: Option<&mut PlayerPixelProbe>) {
        self.masks_mut().fill([0; 32]);
        for index in 0..self.renderer.triangle_count as usize {
            let (head, tail) = prepare_triangle(&self.renderer.triangles[index]);
            {
                if self.renderer.triangles[index].reserved & crate::PLAYER_GEOMETRY != 0 {
                    if let Some(probe) = probe.as_deref_mut() {
                        probe.triangle(&head, &tail);
                    }
                }
                self.heads[index] = head;
                self.tails[index] = tail;
            }
            if tail.top < tail.bottom {
                for band in tail.top / 8..=(tail.bottom - 1) / 8 {
                    self.masks_mut()[band as usize][index / 8] |= 1 << (index & 7);
                }
            }
        }
    }
    /// Accumulated compositor work for the visible bands produced by this pass.
    #[cfg(feature = "span-buffer")]
    pub fn span_stats(&self) -> SpanStats {
        self.span_stats
    }

    #[inline(always)]
    fn masks_mut(&mut self) -> &mut [[u8; 32]; 25] {
        {
            &mut self.masks
        }
    }
    /// Produce the next band. Hidden scene bands leave pixels untouched while
    /// advancing every active edge; an opaque HUD panel must replace the band.
    #[inline(always)]
    pub fn next_band(&mut self, pixels: &mut [u8; BAND_PIXELS], paint_scene: bool) -> Option<u8> {
        self.next_band_with_ambient(pixels, paint_scene, None)
    }

    #[inline(never)]
    pub fn next_band_with_ambient(
        &mut self,
        pixels: &mut [u8; BAND_PIXELS],
        paint_scene: bool,
        ambient: Option<&SpaceDustFrame>,
    ) -> Option<u8> {
        let band = self.next_band;
        if band >= 25 {
            return None;
        }
        self.next_band += 1;
        #[cfg(not(feature = "span-buffer"))]
        let mut coverage_seen = false;
        #[cfg(not(feature = "span-front-to-back"))]
        {
            #[cfg(feature = "span-buffer")]
            let mut spans = spans::SpanBand::new(self.renderer.clear_color);
            if paint_scene {
                #[cfg(not(feature = "span-buffer"))]
                fill_color(pixels, self.renderer.clear_color);
                if let Some(ambient) = ambient {
                    #[cfg(not(feature = "span-buffer"))]
                    ambient.draw_band(band, pixels);
                    #[cfg(feature = "span-buffer")]
                    ambient.draw_band(band, &mut spans);
                }
            }
            for byte in 0..32usize {
                let mut mask = self.masks_mut()[band as usize][byte];
                let mut bit = 0;
                while mask != 0 {
                    if mask & 1 != 0 {
                        let index = byte * 8 + bit;
                        let mut head = self.heads[index];
                        let tail = self.tails[index];
                        let mut paint = |row, first, end, flags| {
                            if paint_scene {
                                #[cfg(not(feature = "span-buffer"))]
                                paint_reference_span(
                                    pixels,
                                    row,
                                    first,
                                    end,
                                    flags,
                                    &mut coverage_seen,
                                );
                                #[cfg(feature = "span-buffer")]
                                spans.geometry_span(row, first, end, flags);
                            }
                        };
                        raster_rows(&mut head, &tail, band * 8, &mut paint);
                        self.heads[index] = head;
                    }
                    mask >>= 1;
                    bit += 1;
                }
            }
            #[cfg(feature = "span-buffer")]
            if paint_scene {
                spans.write_pixels(pixels);
                self.span_stats += spans.stats;
            }
        }
        #[cfg(feature = "span-front-to-back")]
        {
            let mut spans = if paint_scene {
                Some(front::FrontBand::new(self.renderer.clear_color, pixels))
            } else {
                None
            };
            if let Some(spans) = &mut spans {
                // Read copies only: this walk must not advance the persistent
                // heads that the actual reverse pass consumes below.
                for byte in 0..32usize {
                    let mask = self.masks[band as usize][byte];
                    for bit in 0..8 {
                        let index = byte * 8 + bit;
                        if mask & (1 << bit) != 0
                            && self.tails[index].color_flags & crate::TERRAIN_CLEAR_GEOMETRY != 0
                        {
                            let mut head = self.heads[index];
                            let tail = self.tails[index];
                            raster_rows(&mut head, &tail, band * 8, |row, first, end, _| {
                                spans.cover_span(row, first, end, pixels);
                            });
                        }
                    }
                }
            }
            // Reverse sorted positions, including ties. Even a hidden band or
            // a fully owned row must consume each active edge exactly once.
            for byte in (0..32usize).rev() {
                let mask = self.masks[band as usize][byte];
                for bit in (0..8).rev() {
                    if mask & (1 << bit) != 0 {
                        let index = byte * 8 + bit;
                        let mut head = self.heads[index];
                        let tail = self.tails[index];
                        let mut paint = |row, first, end, flags| {
                            if let Some(spans) = &mut spans {
                                spans.geometry_span(row, first, end, flags, pixels);
                            }
                        };
                        raster_rows(&mut head, &tail, band * 8, &mut paint);
                        self.heads[index] = head;
                    }
                }
            }
            if let Some(mut spans) = spans {
                spans.ambient(band, ambient, pixels);
                self.span_stats += spans.stats;
            }
        }
        Some(band)
    }
}

/// The first pixel row (or column) whose centre lies at or after `y`.
#[inline(always)]
fn row_of(y: f32) -> f32 {
    (y - 0.5).ceil()
}

/// An edge from `a` to `b` (`ay <= by`). A horizontal edge never spans a
/// row centre, so its step is never used.
#[inline(always)]
fn prepare_edge(ax: f32, ay: f32, bx: f32, by: f32) -> RasterEdge {
    let step = if ay == by { 0.0 } else { (bx - ax) / (by - ay) };
    RasterEdge { ax, ay, bx, by, step }
}

fn prepare_triangle(triangle: &Triangle) -> (RasterHead, RasterTail) {
    let mut head = RasterHead::EMPTY;
    let mut tail = RasterTail::EMPTY;
    prepare_triangle_into(triangle, &mut head, &mut tail);
    (head, tail)
}

#[inline(never)]
fn prepare_triangle_into(triangle: &Triangle, head: &mut RasterHead, tail: &mut RasterTail) {
    {
        // Sort the corners by row, keeping the parity of the exchanges.
        let mut a = Point2 {
            x: triangle.x[0],
            y: triangle.y[0],
        };
        let mut b = Point2 {
            x: triangle.x[1],
            y: triangle.y[1],
        };
        let mut c = Point2 {
            x: triangle.x[2],
            y: triangle.y[2],
        };
        let mut orientation = 16;
        orientation ^= sort_pair(&mut a, &mut b);
        orientation ^= sort_pair(&mut b, &mut c);
        orientation ^= sort_pair(&mut a, &mut b);
        let Point2 { x: ax, y: ay } = a;
        let Point2 { x: bx, y: by } = b;
        let Point2 { x: cx, y: cy } = c;
        let row = |y: f32| row_of(y).clamp(0.0, HEIGHT as f32) as u8;
        tail.top = row(ay);
        tail.middle = row(by);
        tail.bottom = row(cy);
        tail.color_flags = triangle.color
            | orientation
            | (triangle.reserved & (crate::TERRAIN_CLEAR_GEOMETRY | crate::EXTERIOR_TERRAIN));
        head.long = prepare_edge(ax, ay, cx, cy);
        head.short = prepare_edge(ax, ay, bx, by);
        tail.lower = prepare_edge(bx, by, cx, cy);
    }
}

struct Point2 {
    x: f32,
    y: f32,
}

#[inline(never)]
fn sort_pair(a: &mut Point2, b: &mut Point2) -> u8 {
    if a.y > b.y || (a.y == b.y && a.x > b.x) {
        let x = a.x;
        let y = a.y;
        a.x = b.x;
        a.y = b.y;
        b.x = x;
        b.y = y;
        16
    } else {
        0
    }
}

/// Walk a triangle's rows within one band, reporting every nonempty span as
/// (band row, first, end, color_flags) in top-to-bottom order.
fn raster_rows(
    head: &mut RasterHead,
    tail: &RasterTail,
    band_y: u8,
    mut paint: impl FnMut(usize, usize, usize, u8),
) {
    for y in tail.top.max(band_y)..tail.bottom.min(band_y + 8) {
        let (left, right) = row_span(head, tail, y);
        let first = row_of(left).clamp(0.0, WIDTH as f32) as usize;
        let end = row_of(right).clamp(0.0, WIDTH as f32) as usize;
        if first < end {
            paint((y - band_y) as usize, first, end, tail.color_flags);
        }
    }
}

/// The left and right edges' x at the centre of row `y` (within the triangle).
#[inline(always)]
fn row_span(head: &RasterHead, tail: &RasterTail, y: u8) -> (f32, f32) {
    let long = head.long.x(y);
    let short = if y < tail.middle { head.short.x(y) } else { tail.lower.x(y) };
    if tail.color_flags & 16 != 0 {
        (long, short)
    } else {
        (short, long)
    }
}

fn paint_reference_span(
    pixels: &mut [u8; BAND_PIXELS],
    row: usize,
    first: usize,
    end: usize,
    color_flags: u8,
    coverage_seen: &mut bool,
) {
    let offset = row * WIDTH;
    let span = &mut pixels[offset + first..offset + end];
    let color = color_flags & 15;
    if color_flags & crate::TERRAIN_CLEAR_GEOMETRY != 0 {
        *coverage_seen = true;
        span.fill(color | TERRAIN_CLEAR_INK);
    } else if !*coverage_seen {
        span.fill(color);
    } else if color_flags & crate::EXTERIOR_TERRAIN != 0 {
        for pixel in span {
            if *pixel & TERRAIN_CLEAR_INK == 0 {
                *pixel = color;
            }
        }
    } else {
        for pixel in span {
            *pixel = (*pixel & TERRAIN_CLEAR_INK) | color;
        }
    }
}

/// Approximate VIC-II palette for host previews and quantization distances.
pub const PALETTE_RGB: [[u8; 3]; 16] = [
    [0, 0, 0],
    [255, 255, 255],
    [136, 0, 0],
    [170, 255, 238],
    [204, 68, 204],
    [0, 204, 85],
    [0, 0, 170],
    [238, 238, 119],
    [221, 136, 85],
    [102, 68, 0],
    [255, 119, 119],
    [51, 51, 51],
    [119, 119, 119],
    [170, 255, 102],
    [0, 136, 255],
    [187, 187, 187],
];

const fn color_distances() -> [[u16; 16]; 16] {
    let mut result = [[0; 16]; 16];
    let mut a = 0;
    while a < 16 {
        let mut b = 0;
        while b < 16 {
            let r = PALETTE_RGB[a][0] as i32 - PALETTE_RGB[b][0] as i32;
            let g = PALETTE_RGB[a][1] as i32 - PALETTE_RGB[b][1] as i32;
            let blue = PALETTE_RGB[a][2] as i32 - PALETTE_RGB[b][2] as i32;
            result[a][b] = ((r * r + 2 * g * g + blue * blue) / 4) as u16;
            b += 1;
        }
        a += 1;
    }
    result
}

static COLOR_DISTANCE: [[u16; 16]; 16] = color_distances();

/// Convert one 160x8 band into forty VIC-II multicolor cells. The global
/// background (`$D021`) shows the frame's clear colour; each cell supplies
/// screen high/low nibbles and one color RAM nibble for its other colours.
/// Output bitmap bytes are cell-major, matching the native VIC bitmap layout.
#[inline(never)]
pub fn pack_band(
    pixels: &[u8; BAND_PIXELS],
    previous_screen: &[u8; 40],
    previous_color: &[u8; 40],
    background: u8,
    bitmap: &mut [u8; 320],
    screen: &mut [u8; 40],
    colors: &mut [u8; 40],
) {
    for cell in 0..40 {
        let (cell_bitmap, cell_screen, cell_color) = pack_cell(
            pixels,
            cell,
            [
                previous_screen[cell] >> 4,
                previous_screen[cell] & 15,
                previous_color[cell] & 15,
            ],
            background,
        );
        bitmap[cell * 8..cell * 8 + 8].copy_from_slice(&cell_bitmap);
        screen[cell] = cell_screen;
        colors[cell] = cell_color;
    }
}

/// Quantize one cell of a pixel band: the per-pixel reference the cell-direct
/// rasterizer falls back to for cells with more than three colours besides the
/// background. `old` holds the cell's preceding-frame slot colors (screen
/// high, screen low, color RAM); `background` is the frame's clear colour,
/// which code 0 shows and which therefore needs no slot. Unused slots hold the
/// background colour. Returns the eight bitmap bytes, screen byte and color
/// nibble.
pub fn pack_cell(
    pixels: &[u8; BAND_PIXELS],
    cell: usize,
    old: [u8; 3],
    background: u8,
) -> ([u8; 8], u8, u8) {
    let background = background & 15;
    let mut bitmap = [0u8; 8];
    {
        let mut counts = [0u8; 16];
        let mut hud = 0u16;
        let mut present = 0u16;
        for row in 0..8 {
            for column in 0..4 {
                let pixel = pixels[row * WIDTH + cell * 4 + column];
                counts[(pixel & 15) as usize] += 1;
                present |= 1 << (pixel & 15);
                if pixel & HUD_INK != 0 {
                    hud |= 1 << (pixel & 15);
                }
            }
        }
        // Large stretches of sky, hull, and terrain need no quantization.
        if present & present.wrapping_sub(1) == 0 {
            let color = pixels[cell * 4] & 15;
            let mut slot = 0;
            if color != background {
                slot = 1;
                for i in 0..3 {
                    if old[i] == color {
                        slot = i + 1;
                        break;
                    }
                }
            }
            bitmap.fill(slot as u8 * 0x55);
            let mut palette = [background; 4];
            palette[slot] = color;
            return (bitmap, (palette[1] << 4) | palette[2], palette[3]);
        }
        // The background marks "no colour" below: it is never selected.
        let mut selected = [background; 3];
        let mut selected_bits = 0u16;
        for chosen in &mut selected {
            let mut best = background;
            let mut best_score = 0;
            for color in 0..16 {
                if color == background as usize
                    || counts[color] == 0
                    || selected_bits & (1 << color) != 0
                {
                    continue;
                }
                let score = counts[color] as u16 * 4
                    + if old.contains(&(color as u8)) { 1 } else { 0 }
                    + if hud & (1 << color) != 0 { 256 } else { 0 };
                if score > best_score {
                    best = color as u8;
                    best_score = score;
                }
            }
            *chosen = best;
            if best != background {
                selected_bits |= 1 << best;
            }
        }
        // Retain palette slots when a preceding-frame color is still selected.
        let mut palette = [background; 4];
        let mut assigned = 0u16;
        for slot in 0..3 {
            if selected_bits & (1 << old[slot]) != 0 && assigned & (1 << old[slot]) == 0 {
                palette[slot + 1] = old[slot];
                assigned |= 1 << old[slot];
            }
        }
        for chosen in selected {
            if chosen == background || assigned & (1 << chosen) != 0 {
                continue;
            }
            for slot in &mut palette[1..] {
                if *slot == background {
                    *slot = chosen;
                    assigned |= 1 << chosen;
                    break;
                }
            }
        }
        let mut map = [0u8; 16];
        for color in 0..16 {
            if color == background as usize || counts[color] == 0 {
                continue;
            }
            let mut best_distance = COLOR_DISTANCE[color][background as usize];
            for slot in 1..4 {
                let distance = COLOR_DISTANCE[color][palette[slot] as usize];
                if distance < best_distance {
                    map[color] = slot as u8;
                    best_distance = distance;
                }
            }
        }
        for (row, byte) in bitmap.iter_mut().enumerate() {
            let mut packed = 0;
            for column in 0..4 {
                packed =
                    (packed << 2) | map[(pixels[row * WIDTH + cell * 4 + column] & 15) as usize];
            }
            *byte = packed;
        }
        (bitmap, (palette[1] << 4) | palette[2], palette[3])
    }
}

/// A band-local drawing surface: eight rows of 160 pixels. Colours carry the
/// VIC colour in bits 0-3 and `HUD_INK` in bit 7 (priority ink for the
/// quantizer). The classic pixel band, the cell-direct band and the native
/// cell kernels all implement it, so HUD and text code is written once.
pub trait Canvas {
    /// Paint `[first, end)` of band row `row`.
    fn span(&mut self, row: usize, first: usize, end: usize, color: u8);
    /// Paint one pixel.
    fn plot(&mut self, row: usize, x: usize, color: u8);
    /// Paint a 3x5 glyph whose top-left pixel is (`x`, `row`); all five rows
    /// and three columns lie inside the band.
    fn glyph(&mut self, row: usize, x: usize, rows: &[u8; 5], color: u8) {
        for (dy, &bits) in rows.iter().enumerate() {
            if bits & 4 != 0 {
                self.plot(row + dy, x, color);
            }
            if bits & 2 != 0 {
                self.plot(row + dy, x + 1, color);
            }
            if bits & 1 != 0 {
                self.plot(row + dy, x + 2, color);
            }
        }
    }
}

/// The classic pixel band: one byte per pixel, quantized by `pack_band`.
impl Canvas for [u8; BAND_PIXELS] {
    #[inline(always)]
    fn span(&mut self, row: usize, first: usize, end: usize, color: u8) {
        fill_color(&mut self[row * WIDTH + first..row * WIDTH + end], color);
    }
    #[inline(always)]
    fn plot(&mut self, row: usize, x: usize, color: u8) {
        self[row * WIDTH + x] = color;
    }
    #[inline(always)]
    fn glyph(&mut self, row: usize, x: usize, rows: &[u8; 5], color: u8) {
        let mut offset = row * WIDTH + x;
        for &bits in rows {
            if bits & 4 != 0 {
                self[offset] = color;
            }
            if bits & 2 != 0 {
                self[offset + 1] = color;
            }
            if bits & 1 != 0 {
                self[offset + 2] = color;
            }
            offset += WIDTH;
        }
    }
}

/// Draw a compact 3x5 uppercase/digit font, with a one-pixel advance gap.
#[inline(never)]
pub fn draw_text(band: u8, canvas: &mut impl Canvas, x: i16, y: i16, text: &[u8], color: u8) {
    let row = y.wrapping_sub(band as i16 * 8);
    if band >= 25
        || row as u16 > 3
        || x < 0
        || x > WIDTH as i16 - 3
        || text.len() > (WIDTH + 1 - x as usize) / 4
    {
        draw_text_scaled(band, canvas, x, y, text, color, 1);
        return;
    }
    // Most cockpit labels fit wholly within one band. Check their bounds once
    // instead of repeating scaled-text clipping for every glyph pixel.
    let ink = (color & 15) | HUD_INK;
    let mut cursor = x as usize;
    for &character in text {
        canvas.glyph(row as usize, cursor, glyph(character), ink);
        cursor += 4;
    }
}

/// Integer scaling for title lettering; ordinary HUD text uses scale one.
/// Each lit glyph pixel becomes a `scale`-wide span on `scale` rows.
#[inline(never)]
pub fn draw_text_scaled(
    band: u8,
    canvas: &mut impl Canvas,
    x: i16,
    y: i16,
    text: &[u8],
    color: u8,
    scale: u8,
) {
    let scale = scale.clamp(1, 4) as i16;
    let band_y = band as i16 * 8;
    if band >= 25 || y >= band_y + 8 || y.saturating_add(5 * scale) <= band_y {
        return;
    }
    let ink = (color & 15) | HUD_INK;
    let mut cursor = x;
    for &character in text {
        let glyph = glyph(character);
        let mut glyph_y = y;
        for &bits in glyph {
            for dy in 0..scale {
                let screen_y = glyph_y + dy;
                if screen_y < band_y || screen_y >= band_y + 8 {
                    continue;
                }
                let mut glyph_x = cursor;
                for mask in [4, 2, 1] {
                    if bits & mask != 0 {
                        let first = glyph_x.clamp(0, WIDTH as i16) as usize;
                        let end = glyph_x.saturating_add(scale).clamp(0, WIDTH as i16) as usize;
                        if first < end {
                            canvas.span((screen_y - band_y) as usize, first, end, ink);
                        }
                    }
                    glyph_x = glyph_x.saturating_add(scale);
                }
            }
            glyph_y += scale;
        }
        cursor = cursor.saturating_add(4 * scale);
        if cursor >= WIDTH as i16 {
            break;
        }
    }
}

#[allow(clippy::too_many_arguments)]
#[inline(never)]
pub fn draw_bar(
    band: u8,
    canvas: &mut impl Canvas,
    x: i16,
    y: i16,
    width: u8,
    height: u8,
    value: u16,
    maximum: u16,
    color: u8,
) {
    let band_y = band as i16 * 8;
    if band >= 25 || y >= band_y + 8 || y.saturating_add(height as i16) <= band_y {
        return;
    }
    // Sixteen-bit arithmetic: every caller keeps width × maximum below 65,536
    // (the 152-pixel boss bar uses a maximum of 100).
    debug_assert!(width as u32 * maximum as u32 <= u16::MAX as u32);
    let fill = if maximum == 0 {
        0
    } else {
        (width as u16 * value.min(maximum) / maximum) as i16
    };
    let left = x.clamp(0, WIDTH as i16) as usize;
    let right = x.saturating_add(width as i16).clamp(0, WIDTH as i16) as usize;
    if left >= right {
        return;
    }
    let split = x.saturating_add(fill).clamp(left as i16, right as i16) as usize;
    for row in y..y.saturating_add(height as i16) {
        if row < band_y || row >= band_y + 8 {
            continue;
        }
        let band_row = (row - band_y) as usize;
        if left < split {
            canvas.span(band_row, left, split, color & 15 | HUD_INK);
        }
        if split < right {
            canvas.span(band_row, split, right, 11);
        }
    }
}

/// Fill a pixel slice; the classic pixel band is host-only now that the
/// target paints cells directly.
pub(crate) fn fill_color(pixels: &mut [u8], color: u8) {
    pixels.fill(color);
}

// Glyph bytes are read only while PIXELS is loaded.
static FONT: [[u8; 5]; 43] = [
    [2, 5, 7, 5, 5],
    [6, 5, 6, 5, 6],
    [3, 4, 4, 4, 3],
    [6, 5, 5, 5, 6],
    [7, 4, 6, 4, 7],
    [7, 4, 6, 4, 4],
    [3, 4, 5, 5, 3],
    [5, 5, 7, 5, 5],
    [7, 2, 2, 2, 7],
    [1, 1, 1, 5, 2],
    [5, 5, 6, 5, 5],
    [4, 4, 4, 4, 7],
    [5, 7, 7, 5, 5],
    [5, 7, 7, 7, 5],
    [2, 5, 5, 5, 2],
    [6, 5, 6, 4, 4],
    [2, 5, 5, 3, 1],
    [6, 5, 6, 5, 5],
    [3, 4, 2, 1, 6],
    [7, 2, 2, 2, 2],
    [5, 5, 5, 5, 7],
    [5, 5, 5, 5, 2],
    [5, 5, 7, 7, 5],
    [5, 5, 2, 5, 5],
    [5, 5, 2, 2, 2],
    [7, 1, 2, 4, 7],
    [7, 5, 5, 5, 7],
    [2, 6, 2, 2, 7],
    [6, 1, 2, 4, 7],
    [6, 1, 2, 1, 6],
    [5, 5, 7, 1, 1],
    [7, 4, 6, 1, 6],
    [3, 4, 6, 5, 2],
    [7, 1, 2, 2, 2],
    [2, 5, 2, 5, 2],
    [2, 5, 3, 1, 6],
    [0, 2, 0, 2, 0],
    [0, 0, 7, 0, 0],
    [1, 1, 2, 4, 4],
    [2, 2, 2, 0, 2],
    [0, 0, 0, 0, 2],
    [0, 2, 7, 2, 0],
    [0; 5],
];

#[inline(never)]
pub(crate) fn glyph(c: u8) -> &'static [u8; 5] {
    let index = match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a',
        b'0'..=b'9' => c - b'0' + 26,
        b':' => 36,
        b'-' => 37,
        b'/' => 38,
        b'!' => 39,
        b'.' => 40,
        b'+' => 41,
        _ => 42,
    };
    &FONT[index as usize]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_text_matches_scaled_reference_for_glyphs_clipping_and_bands() {
        for band in [0, 1, 12, 23, 24, 25, 255] {
            for row in -5..=8 {
                let y = band as i16 * 8 + row;
                for x in [-4, -1, 0, 1, 23, 48, 145, 154, 157, 158, 159, 160] {
                    for character in 0..=255u8 {
                        let text = [character; 3];
                        let mut compact = [6; BAND_PIXELS];
                        let mut reference = compact;
                        draw_text(band, &mut compact, x, y, &text, character);
                        draw_text_scaled(band, &mut reference, x, y, &text, character, 1);
                        assert_eq!(
                            compact, reference,
                            "band {band}, x {x}, y {y}, glyph {character}"
                        );
                    }
                }
            }
        }
        for text in [
            b"".as_slice(),
            b"LOWLAND APPROACH",
            &[b'W'; 40],
            &[b'W'; 41],
        ] {
            for x in [0, 1, 2, 48, 157] {
                let mut compact = [11; BAND_PIXELS];
                let mut reference = compact;
                draw_text(0, &mut compact, x, 2, text, 0xff);
                draw_text_scaled(0, &mut reference, x, 2, text, 0xff, 1);
                assert_eq!(compact, reference);
            }
        }
    }
    fn clipped_scenery(sink: &mut impl GeometrySink, index: u8) {
        sink.triangle(
            Vec3::new(0.0, 12.0, NEAR / 2.0),
            Vec3::new(12.0, -12.0, 64.0),
            Vec3::new(-12.0, -12.0, 64.0),
            index & 15,
            0,
        );
    }
    fn tied_foreground(sink: &mut impl GeometrySink, index: u8) {
        let z = if index & 1 == 0 { 42.0 } else { 53.0 };
        sink.triangle(
            Vec3::new(-8.0, -8.0, z),
            Vec3::new(0.0, 8.0, z),
            Vec3::new(8.0, -8.0, z),
            index.wrapping_add(7) & 15,
            0,
        );
    }
    #[test]
    fn staged_scenery_preserves_unread_records_and_foreground_tie_order() {
        for count in [0, 1, 2, 16, 95, 96] {
            let mut direct = Renderer::new();
            let mut staged = Renderer::new();
            direct.begin(6);
            staged.begin(6);
            for index in 0..64 {
                tied_foreground(&mut direct, index);
            }
            for index in 0..count {
                clipped_scenery(&mut direct, index);
            }
            let raw_count = {
                let mut stage = staged.scenery_stage();
                for index in 0..count {
                    clipped_scenery(&mut stage, index);
                }
                stage.count()
            };
            assert_eq!(raw_count, count);
            let prefix = staged.project_scenery(raw_count, 0.0, 0.0);
            assert_eq!(prefix, count as u16 * 2, "every staged input splits");
            for index in 0..64 {
                tied_foreground(&mut staged, index);
            }
            staged.scenery_last(prefix);
            direct.finish();
            staged.finish();
            assert_eq!(staged.triangle_count, 64 + count as u16 * 2);
            assert_eq!((direct.dropped, staged.dropped), (0, 0));
            for (a, b) in direct.triangles[..direct.triangle_count as usize]
                .iter()
                .zip(&staged.triangles[..staged.triangle_count as usize])
            {
                assert_eq!(
                    (a.x, a.y, a.depth, a.color, a.reserved),
                    (b.x, b.y, b.depth, b.color, b.reserved)
                );
            }
            for band in 0..25 {
                let mut expected = [0; BAND_PIXELS];
                let mut actual = [0; BAND_PIXELS];
                direct.render_band(band, &mut expected);
                staged.render_band(band, &mut actual);
                assert_eq!(actual, expected);
            }
        }
    }
    #[test]
    fn scenery_stage_has_a_checked_ninety_six_record_limit() {
        let mut renderer = Renderer::new();
        let count = {
            let mut stage = renderer.scenery_stage();
            for index in 0..97 {
                clipped_scenery(&mut stage, index);
            }
            stage.count()
        };
        assert_eq!(count, SCENERY_CAPACITY as u8);
        assert_eq!(renderer.dropped, 1);
        assert_eq!(renderer.project_scenery(count, 0.0, 0.0), 192);
        // Starting another frame retires both the commands and overflow state.
        renderer.begin(6);
        assert_eq!(renderer.dropped, 0);
        assert_eq!(renderer.scenery_stage().count(), 0);
    }
    #[test]
    fn replayed_scenery_drifts_only_backdrop_records_by_the_sky_parallax() {
        use crate::game::STATIC_SKY;
        let far = |x: f32, y: f32| Vec3::new(x, y, 2350.0);
        let command = |renderer: &Renderer, index: usize| {
            let t = &renderer.triangles[index];
            (t.x, t.y, t.depth, t.color, t.reserved)
        };
        let mut plain = None;
        for (dx, dy) in [(0.0, 0.0), (100.0, 32.0), (-100.0, -32.0), (37.0, -5.0), (12.25, -0.75)] {
            let mut direct = Renderer::new();
            let mut staged = Renderer::new();
            direct.begin(6);
            staged.begin(6);
            {
                let mut stage = staged.scenery_stage();
                stage.triangle(far(-800.0, 300.0), far(0.0, 900.0), far(800.0, 300.0), 14, STATIC_SKY);
                // The depth modifier alone must never make scenery drift.
                stage.triangle(
                    far(-800.0, -300.0),
                    far(0.0, 200.0),
                    far(800.0, -300.0),
                    5,
                    DOUBLE_SKY_DEPTH,
                );
                assert_eq!(stage.count(), 2);
            }
            direct.triangle(
                far(-800.0 - dx, 300.0 - dy),
                far(-dx, 900.0 - dy),
                far(800.0 - dx, 300.0 - dy),
                14,
                STATIC_SKY,
            );
            direct.triangle(far(-800.0, -300.0), far(0.0, 200.0), far(800.0, -300.0), 5, 0);
            assert_eq!(staged.project_scenery(2, dx, dy), 2);
            direct.finish();
            staged.finish();
            for index in 0..2 {
                assert_eq!(
                    command(&direct, index),
                    command(&staged, index),
                    "parallax {dx},{dy}"
                );
            }
            let reference = *plain.get_or_insert((command(&staged, 0), command(&staged, 1)));
            // Backdrop moves against the pan; ordinary scenery never moves.
            assert_eq!(command(&staged, 0) == reference.0, (dx, dy) == (0.0, 0.0));
            assert_eq!(command(&staged, 1), reference.1);
        }
    }
    #[test]
    fn doubled_sky_depth_preserves_projected_shape_and_parallax() {
        use crate::game::STATIC_SKY;
        for (dx, dy) in [(0.0, 0.0), (100.0, 32.0), (-100.0, -32.0), (37.0, -5.0), (12.25, -0.75)] {
            for depth in [2350.0, 3072.0, 3584.0, 4064.0, 2717.5] {
                let mut original = Renderer::new();
                let mut distant = Renderer::new();
                for (renderer, scale, flags) in [
                    (&mut original, 1.0, STATIC_SKY),
                    (&mut distant, 2.0, STATIC_SKY | DOUBLE_SKY_DEPTH),
                ] {
                    let points = [(-800.0, 300.0), (0.0, 900.0), (800.0, 300.0)]
                        .map(|(x, y): (f32, f32)| Vec3::new(x * scale, y * scale, depth * scale));
                    renderer
                        .scenery_stage()
                        .triangle(points[0], points[1], points[2], 14, flags);
                    assert_eq!(renderer.project_scenery(1, dx, dy), 1);
                }
                let a = original.triangles[0];
                let b = distant.triangles[0];
                assert_eq!(
                    (a.x, a.y, a.color, a.reserved),
                    (b.x, b.y, b.color, b.reserved)
                );
                // Doubling every coordinate is exact in binary floating point.
                assert_eq!(b.depth, a.depth * 2.0);
                assert_eq!(
                    b.reserved, STATIC_SKY,
                    "depth modifier retires after projection"
                );
            }
        }
    }
    #[test]
    #[should_panic]
    fn scenery_rotation_rejects_a_corrupted_public_command_count() {
        let mut renderer = Renderer::new();
        renderer.triangle_count = TRIANGLE_CAPACITY as u16 + 1;
        renderer.scenery_last(1);
    }
    #[test]
    fn terrain_clear_coverage_survives_foreground_and_only_blocks_exterior_terrain() {
        for foreground_color in [0, 8] {
            let mut renderer = Renderer::new();
            let mut add = |depth: f32, color, flags| {
                renderer.triangle(
                    Vec3::new(-40.0, -40.0, depth),
                    Vec3::new(0.0, 40.0, depth),
                    Vec3::new(40.0, -40.0, depth),
                    color,
                    flags,
                );
            };
            add(200.0, 1, crate::TERRAIN_CLEAR_GEOMETRY);
            add(150.0, foreground_color, 0);
            // Deliberately misleading terrain key, matching the clipped
            // terrain failure: the protection must outlive the hull color.
            add(100.0, 5, crate::EXTERIOR_TERRAIN);
            renderer.finish();
            let mut expected = [[0; BAND_PIXELS]; 25];
            for band in 0..25 {
                renderer.render_band(band, &mut expected[band as usize]);
            }
            assert_eq!(
                expected[12][4 * WIDTH + 80],
                foreground_color | TERRAIN_CLEAR_INK
            );
            assert!(expected.iter().flatten().any(|&pixel| pixel == 5));
            let mut pass = renderer.raster_pass().unwrap();
            let mut pixels = [0; BAND_PIXELS];
            for band in 0..25 {
                pass.next_band(&mut pixels, true);
                assert_eq!(pixels, expected[band as usize]);
            }
            // Normal geometry can still cover the same protected pixel.
            renderer.begin(0);
            renderer.triangle(
                Vec3::new(-40.0, -40.0, 200.0),
                Vec3::new(0.0, 40.0, 200.0),
                Vec3::new(40.0, -40.0, 200.0),
                1,
                crate::TERRAIN_CLEAR_GEOMETRY,
            );
            renderer.triangle(
                Vec3::new(-40.0, -40.0, 100.0),
                Vec3::new(0.0, 40.0, 100.0),
                Vec3::new(40.0, -40.0, 100.0),
                5,
                0,
            );
            renderer.finish();
            renderer.render_band(12, &mut pixels);
            assert_eq!(pixels[4 * WIDTH + 80], 5 | TERRAIN_CLEAR_INK);
        }
    }

    #[test]
    fn clipping_and_preparation_retain_visibility_flags() {
        for flags in [crate::TERRAIN_CLEAR_GEOMETRY, crate::EXTERIOR_TERRAIN] {
            let mut renderer = Renderer::new();
            renderer.triangle(
                Vec3::new(-16.0, -16.0, NEAR / 2.0),
                Vec3::new(0.0, 16.0, 64.0),
                Vec3::new(16.0, -16.0, 64.0),
                2,
                flags,
            );
            assert_eq!(renderer.triangle_count, 2);
            for triangle in &renderer.triangles[..2] {
                assert_eq!(triangle.reserved & 0x60, flags);
                assert_eq!(prepare_triangle(triangle).1.color_flags & 0x60, flags);
            }
        }
    }

    #[test]
    fn terrain_clear_coverage_bit_does_not_change_packing_or_hud_priority() {
        let mut pixels = [0u8; BAND_PIXELS];
        for (i, pixel) in pixels.iter_mut().enumerate() {
            *pixel = (i % 16) as u8 | if i % 7 == 0 { HUD_INK } else { 0 };
        }
        let mut marked = pixels;
        for (i, pixel) in marked.iter_mut().enumerate() {
            if i % 3 != 0 {
                *pixel |= TERRAIN_CLEAR_INK;
            }
        }
        let pack = |input: &[u8; BAND_PIXELS]| {
            let (mut bitmap, mut screen, mut colors) = ([0; 320], [0; 40], [0; 40]);
            pack_band(
                input,
                &[0x12; 40],
                &[3; 40],
                0,
                &mut bitmap,
                &mut screen,
                &mut colors,
            );
            (bitmap, screen, colors)
        };
        assert_eq!(pack(&pixels), pack(&marked));
    }

    include!("../tools/raster-fixtures.inc.rs");
}
