//! Perspective projection: `x' = cx + sx·x/z` and `y' = cy − sy·y/z`.
//!
//! The C64's picture is 160 × 200 with `(sx, sy) = (80, 133)` about its
//! centre; a host may project into a picture of its own (`set_viewport`).
//! Projected points always lie at or behind the near plane, so `z > 0`.
use crate::Vec3;

/// A picture to project into: its size in pixels, the centre of view and the
/// scale in pixels per unit of `x/z` and `y/z`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub width: f32,
    pub height: f32,
    pub centre: (f32, f32),
    pub scale: (f32, f32),
}

impl Viewport {
    /// The C64's picture.
    pub const C64: Self = Self {
        width: crate::render::WIDTH as f32,
        height: crate::render::HEIGHT as f32,
        centre: (80.0, 100.0),
        scale: (80.0, 133.0),
    };

    #[inline(always)]
    pub fn project(&self, point: Vec3) -> (f32, f32) {
        if point.z <= 0.0 {
            return self.centre;
        }
        let r = 1.0 / point.z;
        (self.centre.0 + point.x * self.scale.0 * r, self.centre.1 - point.y * self.scale.1 * r)
    }
}

std::thread_local! {
    static VIEWPORT: core::cell::Cell<Option<Viewport>> = const { core::cell::Cell::new(None) };
}

/// The picture this thread projects into: `None` (as every thread starts) is the C64's.
pub fn set_viewport(view: Option<Viewport>) {
    VIEWPORT.with(|v| v.set(view));
}

pub fn viewport() -> Option<Viewport> {
    VIEWPORT.with(|v| v.get())
}

#[inline(always)]
fn current() -> Viewport {
    viewport().unwrap_or(Viewport::C64)
}


#[inline(always)]
pub fn project(point: Vec3) -> (f32, f32) {
    current().project(point)
}

/// The picture's size in pixels: where triangles are culled.
pub(crate) fn picture_size() -> (f32, f32) {
    let view = current();
    (view.width, view.height)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_c64_projection_maps_the_view_pyramid_onto_the_picture() {
        assert_eq!(project(Vec3::new(0.0, 0.0, 100.0)), (80.0, 100.0));
        assert_eq!(project(Vec3::new(100.0, 0.0, 100.0)), (160.0, 100.0));
        assert_eq!(project(Vec3::new(-100.0, 75.0, 100.0)), (0.0, 0.25));
        assert_eq!(project(Vec3::new(5.0, 5.0, 0.0)), (80.0, 100.0));
    }

    #[test]
    fn a_host_viewport_replaces_the_c64_picture_on_its_thread() {
        let view = Viewport { width: 640.0, height: 360.0, centre: (320.0, 180.0), scale: (272.0, 239.4) };
        set_viewport(Some(view));
        assert_eq!(project(Vec3::new(0.0, 0.0, 50.0)), (320.0, 180.0));
        assert_eq!(picture_size(), (640.0, 360.0));
        set_viewport(None);
        assert_eq!(picture_size(), (160.0, 200.0));
    }
}
