//! (IMPACT HD's `crates/ihd-crt/src/monitor_rt.rs`, with `trace_shift` added for Chopper 2. Changed here:
//! the face's shape is the picture rectangle's, `face_aspect`, not the scan's, since this card's scan
//! pixels are not square; and `MonitorRt::havoc`.)
//!
//! The Monitor tier: the physical CRT monitor of RayTracedGL1 (`CrtMonitor.cpp` and `EfCrtMon*.comp`,
//! the `rt_crt_*` settings of vkquake-rt), restructured so it runs at 3840 x 2160 on a Raspberry Pi 5.
//!
//! The model is the same:
//! - the video amplifier (an underdamped second-order low-pass), noise and a hum bar;
//! - a spherical glass faceplate, seen through and refracted;
//! - deflection (pincushion, S-linearity, keystone, tilt, breathing);
//! - three misconverged guns whose spot grows with the beam current and toward the corners;
//! - a hexagonal dot-triad shadow mask;
//! - the headroom fit, which lowers the dots' and scanlines' contrast where their peaks would not fit;
//! - halation, room light on the glass and a lit bezel.
//!
//! What changed is where the work is done (docs/validation.md has the measurements):
//! - **The signal, once per scan line.** It runs at twice the scan-out's width, not once per window
//!   row. The amplifier's response to each scan pixel's step is integrated in closed form (the card's
//!   DAC holds a value for a whole clock), and its constants are worked out here, not per pixel.
//! - **The beam in raster space.** It is drawn at twice the scan-out's width by the picture's height,
//!   all three guns from four shared line fetches.
//! - **The mask as a texture.** It is the same pixel-averaged dot triads, tabulated here once for the
//!   pixel's size: one fetch per window pixel instead of 192 square roots.
//! - **The glow from the signal.** It is taken at an eighth of the signal's width.
//! - **One window-sized pass.** Geometry, guns, mask, glass and bezel are done in a single pass, written
//!   straight to the output.
//! - **No phosphor persistence.** P22 decays in 0.4 to 1.6 ms, and 3e-5 of a frame's light is left
//!   16.7 ms later. Its 4K history image is not worth its memory traffic.
//! - **Breathing from the CPU.** The average beam current is read back from the glow and smoothed here.

use super::model::{self, Output};

/// The monitor's settings: vkquake-rt's `rt_crt_*` values and defaults. The tube shows the card's
/// scanlines (`rt_crt_lines` is the mode's line count).
#[derive(Clone, Debug, PartialEq)]
pub struct MonitorRt {
    /// Faceplate curvature, 1 / radius in face half-heights (0..0.45).
    pub curvature: f32,
    /// Shadow mask strength (0..1).
    pub mask: f32,
    /// Triad pitch in window pixels; 0: the picture's height / 700, at least 3.
    pub mask_pitch: f32,
    /// Spot size (1: the reference spot).
    pub spot: f32,
    /// Light scattered in the glass (1: the reference).
    pub halation: f32,
    /// Room light on the glass and the bezel (1: the reference).
    pub reflection: f32,
    /// The bezel's width, in picture half-heights (0..0.3).
    pub bezel: f32,
    /// The raster's size on the face (0.5..1.2; under 1: a black border inside the glass).
    pub size: f32,
    pub pincushion: f32,
    pub linearity: f32,
    pub keystone: f32,
    pub tilt: f32,
    /// Misconvergence, in scan lines (0..0.8 here: the signal pass reads six scan pixels per output texel).
    pub convergence: f32,
    /// How much the raster grows with the average beam current.
    pub breathing: f32,
    /// The video amplifier's bandwidth (0.6..4 here: below 0.6 its response is longer than the signal
    /// pass reads).
    pub bandwidth: f32,
    pub noise: f32,
    pub hum: f32,
    /// sRGB output: the share of the display's white that the tube's average white gets. The rest is
    /// headroom for the dots' and scanlines' crests.
    pub sdr_white: f32,
    /// The lines the tube scans the picture in (0: the picture's own). Fewer than the picture has gives a
    /// lower-resolution signal (the picture filtered down, as wide in proportion): coarser scanlines, a
    /// softer picture, and less work for the passes that run per scan pixel.
    pub lines: u32,
}

impl MonitorRt {
    /// H.A.V.O.C.'s monitor: every line of the card's frame, the raster overscanned to the glass's edge.
    pub fn havoc() -> MonitorRt {
        MonitorRt { lines: 0, size: super::OVERSCAN, ..MonitorRt::default() }
    }
}

impl Default for MonitorRt {
    fn default() -> Self {
        MonitorRt {
            curvature: 0.2,
            mask: 1.0,
            mask_pitch: 0.0,
            spot: 1.0,
            halation: 1.0,
            reflection: 1.0,
            bezel: 0.035,
            size: 0.96,
            pincushion: 0.06,
            linearity: 0.05,
            keystone: 0.004,
            tilt: 0.003,
            convergence: 0.6,
            breathing: 0.012,
            bandwidth: 0.75,
            noise: 0.012,
            hum: 0.006,
            sdr_white: 0.8,
            lines: 360,
        }
    }
}

// These must match mon_common.glsl.
const VIEW_DISTANCE: f32 = 5.5;
const THROW: f32 = 2.2;
const DAMPING: f32 = 0.62;
const CORNER_RADIUS: f32 = 0.07;
const TAP_COUNT: usize = 12;
/// The phosphor dot's radius, in triad pitches.
const DOT_RADIUS: f32 = 0.25;
/// The share of the screen covered by the dots of one colour.
pub const DOT_COVERAGE: f32 = std::f32::consts::PI * DOT_RADIUS * DOT_RADIUS / 0.866_025_4;
/// The mask texture: one period of the lattice, 1 x sqrt(3) triad pitches, in texels of nearly square
/// shape (16 sqrt(3) = 27.7). Its texels are already averaged over a window pixel (a third of a pitch or
/// more), so 16 a pitch resolve them. It is also small: neighbouring window pixels, a third of a pitch
/// apart, read texels 5 apart from 2 KB, which stays in V3D's texture cache. (At 64 a pitch, the fetch
/// cost 2.8 ms a frame at 3840 x 2160; docs/validation.md.)
pub const MASK_SIZE: (u32, u32) = (16, 28);
/// Signal (and beam field) texels per scan pixel. At one, the signal, spot and beam passes cost half what
/// they did at two on the Raspberry Pi 5. The spot's horizontal width has already band-limited the line
/// (docs/validation.md).
pub const SIGNAL_PER_SCAN: u32 = 1;
/// The glow's texel, in signal texels by lines (four scan pixels by four lines).
pub const GLOW_BLOCK: (u32, u32) = (4 * SIGNAL_PER_SCAN, 4);
/// The geometry table's texel, in window pixels.
pub const GEO_BLOCK: u32 = 8;
/// How far the beam's field reaches, in raster units (1: the raster's edge): past it, so the halation
/// shows in the black border between the raster and the bezel.
pub const FIELD_SPAN: f32 = 1.06;

/// The halation's sigma, in face half-heights, and the wide glow's sigma over it.
const HALATION_SIGMA: f32 = 0.022;
const WIDE_OVER_NEAR: f32 = 1.6;
/// The time constant of the high-voltage supply, seconds (breathing).
pub const BEAM_AVG_TIME_S: f32 = 0.06;

/// The shaders' constants (`shaders/mon_globals.glsl`, std140: vec4s only).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct MonGlobals {
    /// The picture rectangle in window pixels: origin, size.
    pub picture: [f32; 4],
    /// Scan-out width (scan pixels), lines, the signal's width (texels), the beam field's height.
    pub frame: [f32; 4],
    /// Curvature, the face's half-width, the view's scale, the raster's size.
    pub tube: [f32; 4],
    /// Pincushion, linearity, keystone, and the raster's size grown by breathing.
    pub raster: [f32; 4],
    /// cos(tilt), sin(tilt), tilt, hum.
    pub yoke: [f32; 4],
    /// The deflection at the face's edges (x, y), convergence, time (seconds).
    pub edge: [f32; 4],
    /// Spot size, mask strength (faded where the triads are too fine for the display), mask pitch in
    /// window pixels, halation.
    pub spot: [f32; 4],
    /// The amplifier's weights for the scan pixels a signal texel reads (`nonzero_taps`), then the first
    /// one's offset from the texel's scan pixel, and how many there are (up to six).
    pub taps: [[f32; 4]; 2],
    /// Headroom, the peak the fit allows for, reflection, the output's scale.
    pub out: [f32; 4],
    /// Window pixels per face unit, noise, the dither's amplitude in code steps, the field's width.
    pub misc: [f32; 4],
    /// The field's reach in raster units (`FIELD_SPAN`), unused, the window's size in pixels.
    pub span: [f32; 4],
    /// The frame's seed, 1 for HDR10, unused, unused.
    pub seed: [u32; 4],
    /// Linear sRGB light to the output's primaries (rows; identity for sRGB, BT.2020 for HDR10).
    pub to_output: [[f32; 4]; 3],
}

const _: () = assert!(std::mem::size_of::<MonGlobals>().is_multiple_of(16));

impl MonGlobals {
    pub fn as_bytes(&self) -> &[u8] {
        // SAFETY: `MonGlobals` is `repr(C)` plain data of 4-byte scalars, read only for upload.
        unsafe { std::slice::from_raw_parts((self as *const MonGlobals).cast::<u8>(), std::mem::size_of::<MonGlobals>()) }
    }
}

/// Everything about a frame that is not a setting.
#[derive(Clone, Copy, Debug)]
pub struct MonFrame {
    pub picture_origin: [f32; 2],
    pub picture_size: [f32; 2],
    /// Scan-out width in scan pixels and lines (`scan_size`).
    pub scan: [u32; 2],
    /// The card's picture, in scan pixels and lines, that the signal pass reads.
    pub card: [u32; 2],
    /// The beam field's size (the signal is as wide).
    pub field: [u32; 2],
    /// The window's size.
    pub window: [u32; 2],
    pub time_s: f32,
    pub seed: u32,
    /// The smoothed average beam current, 0..1.
    pub beam_avg: f32,
}

/// The faceplate's depth at lateral distance `r` from the axis.
fn sag(r: f32, curvature: f32) -> f32 {
    if curvature < 1e-4 {
        return 0.0;
    }
    let radius = 1.0 / curvature;
    radius - (radius * radius - r * r).max(0.0).sqrt()
}

/// Where a point of the faceplate at lateral distance `r` from the axis appears on the screen.
fn project(r: f32, curvature: f32) -> f32 { r * VIEW_DISTANCE / (VIEW_DISTANCE + sag(r, curvature)) }

/// The face's size, chosen so that its edges land at the bezel on the screen: its half-width and the
/// view's scale (RTGL1 `FitFace`).
pub fn fit_face(aspect: f32, bezel: f32, curvature: f32) -> (f32, f32) {
    let view_scale = (1.0 - bezel) / project(1.0, curvature);
    let target = (aspect - bezel) / view_scale;
    let mut x = target;
    for _ in 0..8 {
        x = target * (VIEW_DISTANCE + sag(x, curvature)) / VIEW_DISTANCE;
    }
    (x, view_scale)
}

/// The yoke current that lands the beam at `q` (`crt_deflection` in mon_common.glsl).
fn deflection(q: [f32; 2], curvature: f32) -> [f32; 2] {
    let r2 = q[0] * q[0] + q[1] * q[1];
    let c = curvature;
    let z = c * r2 / (1.0 + (1.0 - c * c * r2).max(0.0).sqrt());
    let t = [q[0] / (THROW - z), q[1] / (THROW - z)];
    let k = 1.0 / (1.0 + t[0] * t[0] + t[1] * t[1]).sqrt();
    [t[0] * k, t[1] * k]
}

/// The amplifier's constants for `bandwidth`, in scan pixels (one scan pixel is one line's height):
/// (a, wd, the response's length, the group delay). The delay is RTGL1's: its twelve taps' mean time.
pub fn amplifier(bandwidth: f32) -> (f32, f32, f32, f32) {
    let wn = std::f32::consts::TAU * bandwidth / 1.1;
    let wd = wn * (1.0 - DAMPING * DAMPING).sqrt();
    let a = DAMPING * wn;
    let t_max = 4.5 / a;
    let step = t_max / TAP_COUNT as f32;
    let (mut sum, mut delay) = (0.0, 0.0);
    for j in 0..TAP_COUNT {
        let t = (j as f32 + 0.5) * step;
        let h = (-a * t).exp() * (wd * t).sin();
        sum += h;
        delay += h * t;
    }
    (a, wd, t_max, delay / sum)
}

/// The integral of the amplifier's impulse response from 0 to `t` (in mon_signal.frag as
/// wd / R^2 - exp(-a t) sin(wd t + phase) / R).
pub fn response_integral(a: f32, wd: f32, t: f32) -> f32 { (wd - (-a * t).exp() * (a * (wd * t).sin() + wd * (wd * t).cos())) / (a * a + wd * wd) }

/// The amplifier's response to the six scan pixels a signal texel reads, as weights. A texel sits at the
/// middle of its scan pixel, so every texel sees the same weights: the response integrated over each
/// scan pixel's clock (the DAC holds its value for one), its group delay compensated. Also the first
/// scan pixel's offset from the texel's own. Misconvergence shifts each gun's raster after this
/// (mon_spot.frag).
pub fn amplifier_taps(bandwidth: f32) -> ([f32; 6], i32) {
    let (a, wd, t_max, delay) = amplifier(bandwidth);
    let f = |t: f32| response_integral(a, wd, t.clamp(0.0, t_max));
    let norm = f(t_max);
    let first = (0.5 + delay - t_max).floor() as i32;
    let mut w = [0.0f32; 6];
    for (j, wj) in w.iter_mut().enumerate() {
        // Scan pixel first + j holds over [first + j, first + j + 1]: the response's age there.
        let e = 0.5 + delay - (first + j as i32) as f32;
        *wj = (f(e) - f(e - 1.0)) / norm;
    }
    (w, first)
}

/// The taps without the zero weights at either end, and how many remain: the signal pass fetches only
/// those (at the default bandwidth two of six, a third of the pass's fetches on the Raspberry Pi 5).
pub fn nonzero_taps((w, first): ([f32; 6], i32)) -> ([f32; 6], i32, usize) {
    let lead = w.iter().position(|&x| x != 0.0).unwrap_or(0);
    let end = w.iter().rposition(|&x| x != 0.0).map_or(lead, |i| i + 1);
    let mut out = [0.0; 6];
    out[..end - lead].copy_from_slice(&w[lead..end]);
    (out, first + lead as i32, end - lead)
}

/// For `mon_trace.frag` (Chopper 2's signal and spot in one pass): where the amplifier's response is one
/// scan pixel or two, it is taken as one bilinear fetch of the card this many scan pixels along from the
/// texel's own: between the two when both weigh in, at the one that does when the other is under a tenth
/// either way (at the usual bandwidth the pixel before weighs -0.06: an overshoot of 6% at edges, which
/// this leaves out). `None` for a longer response (a lower bandwidth), which rings.
pub fn trace_shift(m: &MonitorRt) -> Option<f32> {
    let (w, first, count) = nonzero_taps(amplifier_taps(clamped(m).bandwidth));
    if count > 2 {
        return None;
    }
    let first = first as f32;
    match (w[0], w[1]) {
        (a, b) if a > 0.0 && b >= 0.0 => Some(first + b / (a + b)),
        (a, b) if a.abs() < 0.1 && b > 0.9 => Some(first + 1.0),
        (a, b) if b.abs() < 0.1 && a > 0.9 => Some(first),
        _ => None,
    }
}

/// The triad pitch in window pixels for a picture `picture_height` pixels tall.
pub fn mask_pitch_px(m: &MonitorRt, picture_height: f32) -> f32 { if m.mask_pitch > 0.0 { m.mask_pitch } else { (picture_height / 700.0).max(3.0) } }

/// The settings as the shaders can take them: clamped to the ranges the restructured passes cover.
pub fn clamped(m: &MonitorRt) -> MonitorRt {
    MonitorRt {
        curvature: m.curvature.clamp(0.0, 0.45),
        mask: m.mask.clamp(0.0, 1.0),
        spot: m.spot.max(0.1),
        halation: m.halation.max(0.0),
        reflection: m.reflection.max(0.0),
        bezel: m.bezel.clamp(0.0, 0.3),
        size: m.size.clamp(0.5, 1.2),
        convergence: m.convergence.clamp(-0.8, 0.8),
        bandwidth: m.bandwidth.clamp(0.6, 4.0),
        noise: m.noise.max(0.0),
        sdr_white: m.sdr_white.clamp(0.1, 1.0),
        ..m.clone()
    }
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The face's width over its height: the picture rectangle's (the scan's own where it has no area).
pub fn face_aspect(f: &MonFrame) -> f32 {
    if f.picture_size[0] > 0.0 && f.picture_size[1] > 0.0 { f.picture_size[0] / f.picture_size[1] } else { f.scan[0] as f32 / f.scan[1].max(1) as f32 }
}

/// The shader constants for a frame.
pub fn mon_globals(settings: &MonitorRt, f: &MonFrame, output: Output) -> MonGlobals {
    let m = clamped(settings);
    let aspect = face_aspect(f);
    let (face_half_width, view_scale) = fit_face(aspect, m.bezel, m.curvature);
    let edge = [deflection([face_half_width, 0.0], m.curvature)[0], deflection([0.0, 1.0], m.curvature)[1]];
    let pitch = mask_pitch_px(&m, f.picture_size[1]);
    let mask = m.mask * smoothstep(1.6, 2.4, pitch);
    let (w, first, count) = nonzero_taps(amplifier_taps(m.bandwidth));
    let (headroom, scale, hdr) = match output {
        Output::Sdr => (1.0 / m.sdr_white, m.sdr_white, 0),
        // The tube's average white at the configured paper white; the crests up to the display's peak.
        Output::Hdr { white_nits, peak_nits } => ((peak_nits / white_nits).max(1.0), white_nits / 10_000.0, 1),
    };
    let peak = (1.0 + mask * (1.0 / DOT_COVERAGE - 1.0)) * 1.5;
    let to_output = if hdr == 1 { model::srgb_to_bt2020() } else { [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]] };
    MonGlobals {
        picture: [f.picture_origin[0], f.picture_origin[1], f.picture_size[0], f.picture_size[1]],
        frame: [f.scan[0] as f32, f.scan[1] as f32, f.field[0] as f32, f.field[1] as f32],
        tube: [m.curvature, face_half_width, view_scale, m.size],
        raster: [m.pincushion, m.linearity, m.keystone, m.size * (1.0 + m.breathing * f.beam_avg.clamp(0.0, 1.0))],
        yoke: [m.tilt.cos(), m.tilt.sin(), m.tilt, m.hum],
        edge: [edge[0], edge[1], m.convergence, f.time_s],
        spot: [m.spot, mask, pitch, m.halation],
        taps: [[w[0], w[1], w[2], w[3]], [w[4], w[5], first as f32, count as f32]],
        out: [headroom, peak, m.reflection, scale],
        misc: [view_scale * f.picture_size[1] * 0.5, m.noise, 0.5, f.field[0] as f32],
        span: [FIELD_SPAN, 0.0, f.window[0] as f32, f.window[1] as f32],
        seed: [f.seed, hdr, f.card[0], f.card[1]],
        to_output,
    }
}

/// The point of the outer glass a screen position shows (in picture half-heights from the centre), as
/// mon_geo.glsl `geom` finds it; `None` where the ray passes the sphere.
pub fn glass_point(screen: [f32; 2], view_scale: f32, curvature: f32) -> Option<[f32; 2]> {
    let d = VIEW_DISTANCE;
    let dir = [screen[0] / view_scale, screen[1] / view_scale, d];
    let a = curvature * (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]);
    let b = -2.0 * d * (curvature * d + 1.0);
    let c = curvature * d * d + 2.0 * d;
    let disc = b * b - 4.0 * a * c;
    (disc > 0.0).then(|| {
        let t = 2.0 * c / (-b + disc.sqrt());
        [dir[0] * t, dir[1] * t]
    })
}

/// The scan the tube makes of a card picture `card` (scan pixels, lines): `settings.lines` lines, as wide in
/// proportion; the card's own size when `lines` is 0 or not fewer than the card's.
pub fn scan_size(settings: &MonitorRt, card: [u32; 2]) -> [u32; 2] {
    let lines = settings.lines;
    if lines == 0 || lines >= card[1] || card[1] == 0 {
        return card;
    }
    [((card[0] as u64 * lines as u64 + card[1] as u64 / 2) / card[1] as u64).max(1) as u32, lines]
}

/// The face pass's window rectangles, [x0, y0, x1, y1), by the shader that draws them: inside the glass
/// (mon_face_inner.frag, no bezel), across the glass's edge (mon_face.frag, all of it), and on the bezel
/// alone (mon_face_bezel.frag, no picture). Together they cover the window once.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FaceRegions {
    pub inner: Vec<[u32; 4]>,
    pub edge: Vec<[u32; 4]>,
    pub bezel: Vec<[u32; 4]>,
}

/// The tiles `face_regions` sorts the window into, in pixels.
pub const FACE_TILE: u32 = 32;

/// The window's tiles, sorted by where they lie against the glass's edge, as rectangles (runs of a class
/// along each row of tiles, and rows with the same runs merged).
///
/// The face shader blends picture and bezel over the pixel either side of the edge (signed distance
/// `sd_pix`, from the glass point the geometry table gives): a tile whose every pixel is at least a pixel
/// inside takes the inner shader, at least a pixel outside the bezel shader, and the same pixels then
/// come out of either as they would from the full one. Each tile is sampled every 8 pixels; the margin
/// covers the pixels between samples (the edge distance changes by at most about a pixel a pixel) and
/// the table's interpolation.
pub fn face_regions(settings: &MonitorRt, f: &MonFrame) -> FaceRegions {
    const STEP: u32 = 8;
    const MARGIN: f32 = 10.0;
    let m = clamped(settings);
    let aspect = face_aspect(f);
    let (half_width, view_scale) = fit_face(aspect, m.bezel, m.curvature);
    let scale = 0.5 * f.picture_size[1];
    let pixels_per_unit = view_scale * scale;
    let centre = [f.picture_origin[0] + 0.5 * f.picture_size[0], f.picture_origin[1] + 0.5 * f.picture_size[1]];
    let sd_pix = |x: f32, y: f32| {
        let screen = [(x - centre[0]) / scale, (y - centre[1]) / scale];
        // As mon_geo.glsl: a ray that passes the sphere goes on to the tangent plane.
        let q = glass_point(screen, view_scale, m.curvature).unwrap_or([screen[0] / view_scale, screen[1] / view_scale]);
        let d = [q[0].abs() - half_width + CORNER_RADIUS, q[1].abs() - 1.0 + CORNER_RADIUS];
        let outside = (d[0].max(0.0).powi(2) + d[1].max(0.0).powi(2)).sqrt();
        (outside + d[0].max(d[1]).min(0.0) - CORNER_RADIUS) * pixels_per_unit
    };
    let (w, h) = (f.window[0], f.window[1]);
    let (cols, rows) = (w.div_ceil(FACE_TILE), h.div_ceil(FACE_TILE));
    // 0: inner, 1: edge, 2: bezel.
    let class = |tx: u32, ty: u32| {
        let (x0, y0) = (tx * FACE_TILE, ty * FACE_TILE);
        let (x1, y1) = ((x0 + FACE_TILE).min(w), (y0 + FACE_TILE).min(h));
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        let mut y = y0;
        loop {
            let mut x = x0;
            loop {
                let s = sd_pix(x as f32 + 0.5, y as f32 + 0.5);
                lo = lo.min(s);
                hi = hi.max(s);
                if x + 1 >= x1 {
                    break;
                }
                x = (x + STEP).min(x1 - 1);
            }
            if y + 1 >= y1 {
                break;
            }
            y = (y + STEP).min(y1 - 1);
        }
        if hi <= -1.0 - MARGIN {
            0
        } else if lo >= 1.0 + MARGIN {
            2
        } else {
            1
        }
    };
    // Runs along each row of tiles: (class, first column, end column).
    let mut out = FaceRegions::default();
    // The runs still open, each with the pixel row it began on.
    struct Run {
        class: u8,
        x0: u32,
        x1: u32,
        y0: u32,
    }
    fn flush(runs: &mut Vec<Run>, end_row: u32, out: &mut FaceRegions) {
        for run in runs.drain(..) {
            let r = [run.x0, run.y0, run.x1, end_row];
            match run.class {
                0 => out.inner.push(r),
                1 => out.edge.push(r),
                _ => out.bezel.push(r),
            }
        }
    }
    let mut open: Vec<Run> = Vec::new();
    for ty in 0..rows {
        let mut runs: Vec<(u8, u32, u32)> = Vec::new();
        for tx in 0..cols {
            let c = class(tx, ty);
            let x1 = ((tx + 1) * FACE_TILE).min(w);
            match runs.last_mut() {
                Some(last) if last.0 == c => last.2 = x1,
                _ => runs.push((c, tx * FACE_TILE, x1)),
            }
        }
        let y0 = ty * FACE_TILE;
        let same = open.len() == runs.len() && open.iter().zip(&runs).all(|(o, r)| (o.class, o.x0, o.x1) == *r);
        if !same {
            flush(&mut open, y0, &mut out);
            open = runs.into_iter().map(|(class, x0, x1)| Run { class, x0, x1, y0 }).collect();
        }
    }
    flush(&mut open, h, &mut out);
    out
}

/// The glow passes' Gaussian sigmas in glow texels: the halation's and the wide glow's, both taken from
/// the glow's source. The glow image covers the raster, whose half-height is `size` face half-heights.
pub fn glow_sigmas(settings: &MonitorRt, glow_height: u32) -> (f32, f32) {
    let m = clamped(settings);
    let near = HALATION_SIGMA / m.size * glow_height as f32 * 0.5;
    (near, near * WIDE_OVER_NEAR)
}

/// Distance to the nearest point of a hexagonal lattice of spacing 1 (`hexDistance` in RTGL1).
fn hex_distance(p: [f32; 2]) -> f32 {
    let j = p[1] / 0.866_025_4;
    let i = p[0] - 0.5 * j;
    let (fi, fj) = (i.floor(), j.floor());
    let mut best = f32::MAX;
    for dj in 0..=1 {
        for di in 0..=1 {
            let (ii, jj) = (fi + di as f32, fj + dj as f32);
            let c = [ii + 0.5 * jj, 0.866_025_4 * jj];
            best = best.min(((p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2)).sqrt());
        }
    }
    best
}

/// The three dots' transmission at `m` (triad pitches): RTGL1's `dotMask`.
fn dot_mask(m: [f32; 2]) -> [f32; 3] {
    let shift = [0.5, 0.288_675_1];
    let w = 0.03;
    let mut out = [0.0; 3];
    for (k, o) in out.iter_mut().enumerate() {
        let d = hex_distance([m[0] - k as f32 * shift[0], m[1] - k as f32 * shift[1]]);
        *o = 1.0 - smoothstep(DOT_RADIUS - w, DOT_RADIUS + w, d);
    }
    out
}

/// One period of the shadow mask as RGBA8 texels (`MASK_SIZE`, rows top to bottom), each texel the dots
/// averaged over a window pixel of `pixel_size` triad pitches centred on it, as RTGL1's
/// `dotMaskFiltered` does (4 x 4 samples). The texture repeats; the face pass samples it bilinearly.
pub fn mask_texels(pixel_size: f32) -> Vec<u8> {
    let (w, h) = MASK_SIZE;
    let period_y = 3f32.sqrt();
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let c = [(x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32 * period_y];
            let mut sum = [0.0f32; 3];
            for j in 0..4 {
                for i in 0..4 {
                    let o = [((i as f32 + 0.5) / 4.0 - 0.5) * pixel_size, ((j as f32 + 0.5) / 4.0 - 0.5) * pixel_size];
                    let d = dot_mask([c[0] + o[0], c[1] + o[1]]);
                    (0..3).for_each(|k| sum[k] += d[k]);
                }
            }
            out.extend(sum.iter().map(|s| (s / 16.0 * 255.0).round().clamp(0.0, 255.0) as u8));
            out.push(255);
        }
    }
    out
}

/// An IEEE half to f32.
pub fn f16_to_f32(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = (h >> 10) & 0x1f;
    let frac = (h & 0x3ff) as f32;
    match exp {
        0 => sign * frac * 2f32.powi(-24),
        31 => {
            if frac == 0.0 {
                sign * f32::INFINITY
            } else {
                f32::NAN
            }
        }
        _ => sign * (1.0 + frac / 1024.0) * 2f32.powi(exp as i32 - 15),
    }
}

/// The average luminance of RGBA16F texels (the glow's source, read back): the beam's average current.
pub fn beam_average(texels: &[u8]) -> f32 {
    let mut sum = 0.0f64;
    let mut n = 0usize;
    for t in texels.chunks_exact(8) {
        let c = |i: usize| f16_to_f32(u16::from_le_bytes([t[i], t[i + 1]]));
        let l = 0.2126 * c(0) + 0.7152 * c(2) + 0.0722 * c(4);
        if l.is_finite() {
            sum += l as f64;
        }
        n += 1;
    }
    if n == 0 { 0.0 } else { (sum / n as f64).clamp(0.0, 1.0) as f32 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_constants_have_the_std140_layout() {
        assert_eq!(std::mem::size_of::<MonGlobals>(), 16 * 16);
        assert_eq!(std::mem::offset_of!(MonGlobals, seed), 12 * 16);
        assert_eq!(std::mem::offset_of!(MonGlobals, to_output), 13 * 16);
        let glsl = include_str!("../../shaders/mon_globals.glsl");
        for field in ["picture", "frame", "tube", "raster", "yoke", "edge", "spot", "taps", "out_", "misc", "span", "seed", "to_output"] {
            assert!(glsl.contains(&format!(" {field};")) || glsl.contains(&format!(" {field}[2];")) || glsl.contains(&format!(" {field}[3];")), "{field} in mon_globals.glsl");
        }
    }

    /// At the usual bandwidth the amplifier is one bilinear fetch.
    #[test]
    fn the_usual_amplifier_is_one_fetch() {
        let taps = nonzero_taps(amplifier_taps(MonitorRt::default().bandwidth));
        // Two scan pixels, the first weighing -0.06: the texel's own pixel alone.
        assert_eq!(trace_shift(&MonitorRt::default()), Some(0.0), "{taps:?}");
        assert_eq!(trace_shift(&MonitorRt { bandwidth: 0.6, ..Default::default() }), None);
    }

    #[test]
    fn the_face_reaches_the_bezel() {
        for curvature in [0.0, 0.2, 0.45] {
            let (half_width, view_scale) = fit_face(16.0 / 9.0, 0.035, curvature);
            assert!((project(1.0, curvature) * view_scale - (1.0 - 0.035)).abs() < 1e-5);
            assert!((project(half_width, curvature) * view_scale - (16.0 / 9.0 - 0.035)).abs() < 1e-3, "curvature {curvature}");
        }
    }

    /// A constant signal passes unchanged: the weights a pixel's step response gives the scan pixels
    /// sum to one over the response's length.
    #[test]
    fn the_amplifier_keeps_a_flat_field_flat() {
        for bw in [0.6, 0.75, 2.0, 4.0] {
            let (a, wd, t_max, delay) = amplifier(bw);
            assert!(t_max < 2.2 && delay > 0.0 && delay < t_max, "bandwidth {bw}: {t_max} {delay}");
            let f = |t: f32| response_integral(a, wd, t.clamp(0.0, t_max));
            let norm = f(t_max);
            let x = 10.3;
            let sum: f32 = (0..20).map(|k| f(x + delay - k as f32) - f(x + delay - k as f32 - 1.0)).sum::<f32>() / norm;
            assert!((sum - 1.0).abs() < 1e-4, "bandwidth {bw}: {sum}");
            // Underdamped: an edge overshoots.
            let step = |x: f32| (0..20).filter(|&k| k >= 10).map(|k| f(x + delay - k as f32) - f(x + delay - k as f32 - 1.0)).sum::<f32>() / norm;
            let top = (0..40).map(|i| step(10.0 + i as f32 * 0.1)).fold(0.0, f32::max);
            assert!(top > 1.02, "bandwidth {bw}: the edge rings ({top})");
        }
    }

    /// The six taps hold the whole response at every bandwidth allowed, and a flat field stays flat.
    #[test]
    fn the_signal_pass_reads_enough_scan_pixels() {
        for bw in [0.6, 0.75, 4.0] {
            let (_, _, t_max, _) = amplifier(bw);
            // A response shorter than 5 scan pixels touches at most 6 of them.
            assert!(t_max < 5.0, "{t_max}");
            let (w, first) = amplifier_taps(bw);
            assert!((w.iter().sum::<f32>() - 1.0).abs() < 1e-4, "bandwidth {bw}: {w:?}");
            // Without the zeros: the same weights on the same scan pixels.
            let (t, t_first, count) = nonzero_taps((w, first));
            for (j, &wj) in w.iter().enumerate() {
                let k = first + j as i32 - t_first;
                let tj = if (0..count as i32).contains(&k) { t[k as usize] } else { 0.0 };
                assert_eq!(tj, wj, "bandwidth {bw}: tap {j}");
            }
            assert!((-6..=0).contains(&first), "{first}");
            assert!(w.iter().any(|&x| x < 0.0) || bw > 2.0, "bandwidth {bw}: the response rings: {w:?}");
        }
    }

    #[test]
    fn the_mask_texture_averages_to_the_dots_coverage() {
        let texels = mask_texels(1.0 / 3.0);
        let n = (MASK_SIZE.0 * MASK_SIZE.1) as f32;
        for k in 0..3 {
            let mean = texels.chunks_exact(4).map(|t| t[k] as f32 / 255.0).sum::<f32>() / n;
            assert!((mean / DOT_COVERAGE - 1.0).abs() < 0.02, "channel {k}: {mean} against {DOT_COVERAGE}");
        }
        // The dots show: some texels are lit, others dark.
        let (lo, hi) = texels.chunks_exact(4).fold((255, 0), |(lo, hi), t| (lo.min(t[1]), hi.max(t[1])));
        assert!(lo < 20 && hi > 150, "{lo}..{hi}");
    }

    /// The face regions cover the window once, and each pixel's class holds against the edge distance
    /// taken at that pixel: inner at least a pixel inside, bezel at least a pixel outside.
    #[test]
    fn the_face_regions_sort_every_pixel_rightly() {
        for (curvature, window) in [(0.0, [3840u32, 2160u32]), (0.2, [3840, 2160]), (0.45, [3840, 2160]), (0.2, [1920, 1080]), (0.2, [1000, 700])] {
            let f = MonFrame { picture_origin: [0.0; 2], picture_size: [window[0] as f32, window[1] as f32], scan: [960, 540], card: [960, 540], field: [960, window[1]], window, time_s: 0.0, seed: 0, beam_avg: 0.0 };
            let m = MonitorRt { curvature, ..MonitorRt::default() };
            let r = face_regions(&m, &f);
            let (w, h) = (window[0] as usize, window[1] as usize);
            let mut class = vec![u8::MAX; w * h];
            for (c, list) in [(0u8, &r.inner), (1, &r.edge), (2, &r.bezel)] {
                for &[x0, y0, x1, y1] in list {
                    for y in y0..y1 {
                        for x in x0..x1 {
                            let k = y as usize * w + x as usize;
                            assert_eq!(class[k], u8::MAX, "({x}, {y}) drawn twice");
                            class[k] = c;
                        }
                    }
                }
            }
            assert!(class.iter().all(|&c| c != u8::MAX), "a pixel is not drawn");
            let (half_width, view_scale) = fit_face(face_aspect(&f), m.bezel, curvature);
            let scale = 0.5 * window[1] as f32;
            let ppu = view_scale * scale;
            let mut counts = [0usize; 3];
            for y in (0..h).step_by(3) {
                for x in (0..w).step_by(3) {
                    let c = class[y * w + x];
                    counts[c as usize] += 1;
                    let screen = [(x as f32 + 0.5 - 0.5 * w as f32) / scale, (y as f32 + 0.5 - 0.5 * h as f32) / scale];
                    let q = glass_point(screen, view_scale, curvature).unwrap_or([screen[0] / view_scale, screen[1] / view_scale]);
                    let d = [q[0].abs() - half_width + CORNER_RADIUS, q[1].abs() - 1.0 + CORNER_RADIUS];
                    let sd = ((d[0].max(0.0).powi(2) + d[1].max(0.0).powi(2)).sqrt() + d[0].max(d[1]).min(0.0) - CORNER_RADIUS) * ppu;
                    match c {
                        0 => assert!(sd <= -3.0, "curvature {curvature} {window:?}: inner ({x}, {y}) at {sd}"),
                        2 => assert!(sd >= 3.0, "curvature {curvature} {window:?}: bezel ({x}, {y}) at {sd}"),
                        _ => {}
                    }
                }
            }
            let total = counts.iter().sum::<usize>() as f32;
            let edge = counts[1] as f32 / total;
            let draws = r.inner.len() + r.edge.len() + r.bezel.len();
            assert!(edge < if window[0] >= 3840 { 0.1 } else { 0.2 }, "curvature {curvature} {window:?}: {edge} of the window takes the full shader");
            assert!(draws < 400, "{draws} draws");
            println!("curvature {curvature} {window:?}: inner {:.3}, edge {edge:.3}, bezel {:.3}, {draws} draws", counts[0] as f32 / total, counts[2] as f32 / total);
        }
    }

    #[test]
    fn halves_decode() {
        assert_eq!(f16_to_f32(0x3c00), 1.0);
        assert_eq!(f16_to_f32(0x3800), 0.5);
        assert_eq!(f16_to_f32(0xc000), -2.0);
        assert_eq!(f16_to_f32(0), 0.0);
        let white: Vec<u8> = [0x3c00u16, 0x3c00, 0x3c00, 0x3c00].iter().flat_map(|h| h.to_le_bytes()).collect();
        assert!((beam_average(&white) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn hdr10_keeps_the_crests() {
        let f = MonFrame { picture_origin: [0.0; 2], picture_size: [3840.0, 2160.0], scan: [960, 540], card: [960, 540], field: [1920, 2160], window: [3840, 2160], time_s: 0.0, seed: 0, beam_avg: 0.5 };
        let sdr = mon_globals(&MonitorRt::default(), &f, Output::Sdr);
        let hdr = mon_globals(&MonitorRt::default(), &f, Output::Hdr { white_nits: 200.0, peak_nits: 1000.0 });
        assert!((sdr.out[0] - 1.25).abs() < 1e-6 && (hdr.out[0] - 5.0).abs() < 1e-6);
        assert_eq!(hdr.seed[1], 1);
        assert!((sdr.spot[2] - 2160.0 / 700.0).abs() < 1e-4, "the mask pitch at 4K");
        assert!(sdr.raster[3] > sdr.tube[3], "breathing grows the raster's divisor");
    }
}
