//! How much detail the scene is drawn in. The C64 draws a far actor as a small proxy of its model, a
//! far orbital rock as its six-vertex silhouette, and no more than 174 foreground triangles a frame.
//! A host that has the time for them can ask for the models themselves at every distance: only a frame
//! that would overflow the renderer's command list still falls back to proxies.

#[cfg(any(test, feature = "host-tools"))]
std::thread_local! {
    static FULL: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
}

/// The detail this thread draws in: `true` is every model in full, `false` (as every thread starts) the
/// C64's levels of detail.
#[cfg(any(test, feature = "host-tools"))]
pub fn set_full(full: bool) { FULL.with(|f| f.set(full)); }

#[inline(always)]
pub(crate) fn full() -> bool {
    #[cfg(any(test, feature = "host-tools"))]
    return FULL.with(|f| f.get());
    #[cfg(not(any(test, feature = "host-tools")))]
    false
}

/// The most foreground triangles a frame takes.
#[inline(always)]
pub(crate) fn foreground_limit() -> u16 { if full() { crate::render::TRIANGLE_CAPACITY as u16 } else { 174 } }
