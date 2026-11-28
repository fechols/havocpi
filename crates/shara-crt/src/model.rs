//! The CRT model's CPU side (docs/crt.md): the monitor's physical parameters with their defaults, the
//! derived per-frame constants the shaders read (`Globals`), the P22 phosphor colour matrix, the weight of
//! a frame's light on a host refresh, and the shadow-mask coverage. Every quantity is in
//! physical units (mm, nits, seconds) so the shaders are scale-free. The tube is sized to the mode: its
//! scanlines keep the 0.375 mm pitch of a Commodore 1960 showing 480 lines on its 240 x 180 mm active
//! area, and its width follows the scan-out's aspect (scan pixels are square on the faceplate), so a
//! 720 x 540 scan-out is a 270 x 202.5 mm picture and the 16:9 960 x 540 one 360 x 202.5 mm.

/// The monitor and its front-panel controls. Defaults describe a Commodore 1960 (14" 90° Hitachi in-line
/// tube, 0.28 mm dot-trio shadow mask, P22 phosphors); values marked "to calibrate" in docs/crt.md are
/// literature-typical, not measured.
#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    /// Distance between scanlines on the faceplate, mm (the active picture is `lines` of them high and
    /// as wide as the scan-out's aspect makes it: `picture_mm`).
    pub line_pitch_mm: f32,
    /// The picture's width over its height on the faceplate. `None`: square scan pixels (the width
    /// follows the scan-out). `Some(4.0 / 3.0)`: a home computer's picture filling a 4:3 tube, whatever
    /// its dot clock (H.A.V.O.C.'s 384 x 272 scan-out).
    pub display_aspect: Option<f32>,
    /// Low-current spot full width at half maximum, mm (the round Gaussian spot's size on a dark grey).
    pub spot_fwhm_mm: f32,
    /// Spot growth with beam current: FWHM × (1 + k × light^(2/3)).
    pub spot_bloom_k: f32,
    /// Spot growth toward the corners (dynamic-focus residual): × (1 + k × r²).
    pub spot_focus_k: f32,
    /// Front-panel focus (multiplies the spot size).
    pub focus: f32,
    /// Video amplifier rise time as a Gaussian σ in scan clocks (bandwidth limit of the analog path).
    pub amp_sigma_px: f32,
    /// Electro-optical transfer: light = (contrast × video + brightness)^gamma.
    pub gamma: f32,
    pub brightness: f32,
    pub contrast: f32,
    /// Red/blue landing offset from green in mm: centre and corner (horizontal, the in-line gun's main
    /// error); the front-panel `convergence` scales both.
    pub convergence_center_mm: f32,
    pub convergence_corner_mm: f32,
    pub convergence: f32,
    /// Shadow mask: horizontal triad pitch (the "0.28 mm dot pitch" tube's 0.2425 mm column pitch),
    /// vertical hole pitch, and the emitting dot's diameter.
    pub mask_pitch_mm: [f32; 2],
    pub mask_dot_mm: f32,
    /// How much of the mask's structure to show: `None` decides by pixel density (auto), `Some(0.0)` off,
    /// `Some(1.0)` the full physical contrast (the lit dots are then about 1 / `mask_mean` times the
    /// picture's mean, more than any display's headroom).
    pub mask_strength: Option<f32>,
    /// Diffuse glow (phosphor-layer scatter and halation) as a Gaussian σ in mm and its energy share.
    pub glow_sigma_mm: f32,
    pub glow_energy: f32,
    /// Corner darkening (glass absorption and mask landing loss) at the picture corners, 0..1.
    pub vignette: f32,
    /// Faceplate curvature as barrel distortion at the corners, 0 = rectilinear (yoke-corrected raster).
    pub curvature: f32,
    /// Spread each virtual frame's light evenly over the host frames it covers (no 60 Hz flicker on fast
    /// displays); `false` shows the physical pulse-and-decay.
    pub integrate_persistence: bool,
    /// White point: 9300 K (the factory white of 1990 computer monitors) or D65.
    pub white_d65: bool,
    /// Peak white in nits before the mask and the display mapping; `sdr_white_nits` is the display's.
    pub peak_nits: f32,
    pub sdr_white_nits: f32,
}

impl Default for Monitor {
    fn default() -> Self {
        Monitor {
            line_pitch_mm: 0.375,
            display_aspect: None,
            spot_fwhm_mm: 0.28,
            spot_bloom_k: 0.35,
            spot_focus_k: 0.25,
            focus: 1.0,
            amp_sigma_px: 0.45,
            gamma: 2.4,
            brightness: 0.0,
            contrast: 1.0,
            convergence_center_mm: 0.03,
            convergence_corner_mm: 0.15,
            convergence: 1.0,
            mask_pitch_mm: [0.2425, 0.28],
            mask_dot_mm: 0.07,
            mask_strength: None,
            glow_sigma_mm: 2.0,
            glow_energy: 0.05,
            vignette: 0.16,
            curvature: 0.0,
            integrate_persistence: true,
            white_d65: false,
            peak_nits: 100.0,
            sdr_white_nits: 100.0,
        }
    }
}

impl Monitor {
    /// The active picture in mm for a scan-out of `scan` (width, lines): the lines at the line pitch, and
    /// square scan pixels unless `display_aspect` sets the width.
    pub fn picture_mm(&self, scan: [u32; 2]) -> [f32; 2] {
        let height = scan[1] as f32 * self.line_pitch_mm;
        [self.display_aspect.map_or(scan[0] as f32 * self.line_pitch_mm, |a| height * a), height]
    }

    /// A 1084-class 14" home-computer monitor showing H.A.V.O.C.'s picture: 360 lines of square pixels on
    /// a picture about 190 mm high and as wide as the mode makes it, a coarser 0.42 mm dot-trio mask,
    /// and the softer video of a home computer.
    pub fn havoc() -> Monitor {
        Monitor {
            line_pitch_mm: 0.53,
            display_aspect: None,
            spot_fwhm_mm: 0.40,
            amp_sigma_px: 0.6,
            mask_pitch_mm: [0.36, 0.42],
            mask_dot_mm: 0.11,
            ..Monitor::default()
        }
    }
}

/// Per-frame constants for the shaders (std140: vec4-aligned fields).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Globals {
    pub picture_origin: [f32; 2], // window pixels
    pub picture_size: [f32; 2],
    pub scan: [f32; 2],           // scan_width, height
    pub picture_mm: [f32; 2],
    pub field_size: [f32; 2],     // the beam pass's render target in pixels
    pub aspect: u32,              // scan clocks per image pixel
    pub lines: u32,               // visible scanlines
    pub spot_sigma_mm: f32,       // low-current σ after focus
    pub spot_bloom_k: f32,
    pub spot_focus_k: f32,
    pub amp_sigma_px: f32,
    pub gamma: f32,
    pub brightness: f32,
    pub contrast: f32,
    /// The largest share the beam's weight table can hold, which its ten bits are scaled to: a row
    /// cannot take more of a line than the line's pitch over the row's height (all of its light), nor
    /// more than the peak of the sharpest spot (low current, picture centre) allows.
    pub lut_range: f32,
    pub convergence_mm: [f32; 2], // centre, corner
    pub mask_pitch_mm: [f32; 2],
    pub mask_dot_mm: f32,
    pub mask_strength: f32,
    pub mask_mean: f32,           // mean transmission of one channel's dots
    pub glow_energy: f32,
    pub glow_sigma_px: f32,       // in glow-texture pixels
    pub vignette: f32,
    pub curvature: f32,
    pub exposure: f32,            // light 1.0 in units of the output's peak, before the shoulder
    pub pq_scale: f32,            // HDR10 only: the output's peak in units of 10000 nits
    pub emission: f32,            // weight of this frame's light on this host refresh
    pub glow_uv: [f32; 2],        // the picture's extent in the glow image, whose last texels may reach past it
    pub p22_to_output: [[f32; 4]; 3], // P22 light to the output's primaries, row-major rows as vec4 (w unused)
    /// The mask's table (`mask_lut.frag`): the lattice's periods across the picture (two columns of
    /// triads, one hole pitch), what a texel's 1.0 adds to a gun's light at this strength, and one over
    /// the largest share of a window pixel one gun's dots can cover (the table's scale).
    pub mask_table: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<Globals>().is_multiple_of(16) && std::mem::size_of::<Globals>() <= 256);

impl Globals {
    pub fn as_bytes(&self) -> &[u8] {
        // SAFETY: `Globals` is `repr(C)` plain data without padding bytes that matter to the GPU (every
        // field is a 4-byte scalar or array of them), read only for upload.
        unsafe { std::slice::from_raw_parts((self as *const Globals).cast::<u8>(), std::mem::size_of::<Globals>()) }
    }
}

/// What the composite pass writes for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Output {
    /// sRGB, eight bits: light 1.0 is the display's white, and the shoulder ends there.
    Sdr,
    /// HDR10 (BT.2020 primaries, the PQ curve, ten bits): a full white picture averages `white_nits`,
    /// and the shoulder ends at the display's `peak_nits`.
    Hdr { white_nits: f32, peak_nits: f32 },
}

/// The time between two host presents and two virtual frames, for the weight of a frame's light.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    pub host_dt_s: f32,
    pub virtual_dt_s: f32,
    /// The frame being shown is new (true) or a repeat of the previous virtual frame.
    pub new_frame: bool,
}

/// Builds the shader constants for a frame.
#[allow(clippy::too_many_arguments)]
pub fn globals(
    monitor: &Monitor,
    picture_origin: [f32; 2],
    picture_size: [f32; 2],
    scan: [u32; 2],
    aspect: u32,
    field_size: [u32; 2],
    glow_size: [u32; 2],
    timing: Timing,
    output: Output,
) -> Globals {
    let fwhm_to_sigma = 1.0 / 2.354_82;
    let picture_mm = monitor.picture_mm(scan);
    // A glow texel is four scan pixels by four scanlines.
    let mm_per_glow_px = 4.0 * picture_mm[0] / scan[0] as f32;
    let mm_per_scan_px = picture_mm[0] / scan[0] as f32;
    let spot_sigma_mm = monitor.spot_fwhm_mm * fwhm_to_sigma * monitor.focus;
    // Horizontal blur in scan pixels: the amplifier's rise time and the round spot's width, in quadrature.
    let amp_sigma_px = (monitor.amp_sigma_px.powi(2) + (spot_sigma_mm / mm_per_scan_px).powi(2)).sqrt();
    let px_per_triad = picture_size[0] / picture_mm[0] * monitor.mask_pitch_mm[0];
    // Light 1.0 (a full white before the mask) in units of the output's peak.
    let front_panel = monitor.peak_nits / monitor.sdr_white_nits;
    let (exposure, pq_scale) = match output {
        Output::Sdr => (front_panel, 0.0),
        Output::Hdr { white_nits, peak_nits } => (front_panel * white_nits / peak_nits.max(white_nits), peak_nits.max(white_nits) / 10_000.0),
    };
    let mask_mean = mask_mean_transmission(monitor);
    let mask_strength = match (monitor.mask_strength, output) {
        (Some(s), _) => s.clamp(0.0, 1.0),
        // Below 2.5 window pixels per triad the lattice cannot be resolved and would only alias.
        (None, _) if px_per_triad < 2.5 => 0.0,
        // Without headroom the lattice is shown at half its contrast and its peaks go into the shoulder.
        (None, Output::Sdr) => 0.5,
        // With headroom: the strongest lattice a full white still fits under the display's peak with.
        // A window pixel holds at most `cover` of a lit dot, which the composite pass shows at
        // 1 + strength x (cover / mask_mean - 1) times the mean.
        (None, Output::Hdr { .. }) => {
            let footprint = (picture_mm[0] / picture_size[0]) * (picture_mm[1] / picture_size[1]);
            let dot = std::f32::consts::PI * (monitor.mask_dot_mm / 2.0).powi(2);
            let gain = (dot / footprint).min(1.0) / mask_mean;
            if gain > 1.0 { ((1.0 / exposure - 1.0) / (gain - 1.0)).clamp(0.0, 1.0) } else { 1.0 }
        }
    };
    // The largest share of a window pixel that one gun's dots cover: a pixel reaches a dot within the
    // dot's width of it, so at most this many dots across and down (and never more than all of it).
    let footprint_mm = [picture_mm[0] / picture_size[0].max(1.0), picture_mm[1] / picture_size[1].max(1.0)];
    let dots = |axis: usize| ((footprint_mm[axis] + monitor.mask_dot_mm) / monitor.mask_pitch_mm[axis]).ceil();
    let dot_area = std::f32::consts::PI * (monitor.mask_dot_mm / 2.0).powi(2);
    let mask_peak = (1.05 * dot_area * dots(0) * dots(1) / (footprint_mm[0] * footprint_mm[1])).clamp(1e-4, 1.0);
    Globals {
        picture_origin,
        picture_size,
        scan: [scan[0] as f32, scan[1] as f32],
        picture_mm,
        field_size: [field_size[0] as f32, field_size[1] as f32],
        aspect,
        lines: scan[1],
        spot_sigma_mm,
        spot_bloom_k: monitor.spot_bloom_k,
        spot_focus_k: monitor.spot_focus_k,
        amp_sigma_px,
        gamma: monitor.gamma,
        brightness: monitor.brightness,
        contrast: monitor.contrast,
        lut_range: (field_size[1] as f32 / scan[1] as f32).min(picture_mm[1] / scan[1] as f32 / (spot_sigma_mm * (2.0 * std::f32::consts::PI).sqrt())),
        convergence_mm: [monitor.convergence_center_mm * monitor.convergence, monitor.convergence_corner_mm * monitor.convergence],
        mask_pitch_mm: monitor.mask_pitch_mm,
        mask_dot_mm: monitor.mask_dot_mm,
        mask_strength,
        mask_mean,
        glow_energy: monitor.glow_energy,
        // The blur's own sigma: the block a glow texel averages (a box, variance 1/12) and the bilinear
        // tap that reads the glow (1/6) have already spread the light.
        glow_sigma_px: ((monitor.glow_sigma_mm / mm_per_glow_px).powi(2) - 0.25).max(0.25).sqrt(),
        vignette: monitor.vignette,
        curvature: monitor.curvature,
        exposure,
        pq_scale,
        emission: emission_weight(monitor, timing),
        glow_uv: [scan[0] as f32 / (4 * glow_size[0]) as f32, scan[1] as f32 / (4 * glow_size[1]) as f32],
        p22_to_output: p22_to(monitor.white_d65, matches!(output, Output::Hdr { .. })),
        mask_table: [
            picture_mm[0] / (2.0 * monitor.mask_pitch_mm[0]),
            picture_mm[1] / monitor.mask_pitch_mm[1],
            mask_strength * mask_peak / mask_mean.max(1e-4),
            1.0 / mask_peak,
        ],
    }
}

/// Whether the video path needs its wide kernel (`decode_wide.frag`, seven scan pixels each side) or the
/// default three do: a gun lands up to half a scan pixel and its convergence error from the nearest
/// pixel's centre, and the first pixel left out must weigh under 0.001 of the Gaussian's peak (3.72 sigma).
pub fn wide_video_path(g: &Globals) -> bool {
    let conv_px = (g.convergence_mm[0].abs() + g.convergence_mm[1].abs()) * g.scan[0] / g.picture_mm[0];
    3.5 - conv_px < 3.72 * g.amp_sigma_px
}

/// The weight of this frame's light on a host refresh. Integrated mode shares each virtual frame's light
/// evenly over the host frames showing it; physical mode puts all of it on the first of them and leaves
/// the repeats dark, as the tube did between two fields. No tail of the last field is carried over: P22's
/// slowest phosphor (red, 0.43 ms) is down to 0.00006 of its light after a 240 Hz frame.
pub fn emission_weight(monitor: &Monitor, t: Timing) -> f32 {
    if monitor.integrate_persistence {
        1.0
    } else if t.new_frame {
        (t.virtual_dt_s / t.host_dt_s.max(1e-4)).max(1.0)
    } else {
        0.0
    }
}

/// Mean transmission of one gun's dots: dot area over the lattice cell per colour.
pub fn mask_mean_transmission(monitor: &Monitor) -> f32 {
    let [ph, pv] = monitor.mask_pitch_mm;
    let r = monitor.mask_dot_mm / 2.0;
    (std::f32::consts::PI * r * r / (ph * pv)).min(1.0 / 3.0)
}

/// Chromaticities of SMPTE C (the P22 phosphor set) and the two white points.
const P22_R: (f64, f64) = (0.630, 0.340);
const P22_G: (f64, f64) = (0.310, 0.595);
const P22_B: (f64, f64) = (0.155, 0.070);
const WHITE_D65: (f64, f64) = (0.3127, 0.3290);
/// 9300 K + 27 MPCD, the factory white of Japanese-built monitors of the period.
const WHITE_9300: (f64, f64) = (0.2848, 0.2932);

fn mul3(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut m = [[0.0; 3]; 3];
    for (i, row) in m.iter_mut().enumerate() {
        for (j, cell) in row.iter_mut().enumerate() {
            *cell = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    m
}

fn inverse3(m: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    let inv = 1.0 / det;
    [
        [
            (m[1][1] * m[2][2] - m[1][2] * m[2][1]) * inv,
            (m[0][2] * m[2][1] - m[0][1] * m[2][2]) * inv,
            (m[0][1] * m[1][2] - m[0][2] * m[1][1]) * inv,
        ],
        [
            (m[1][2] * m[2][0] - m[1][0] * m[2][2]) * inv,
            (m[0][0] * m[2][2] - m[0][2] * m[2][0]) * inv,
            (m[0][2] * m[1][0] - m[0][0] * m[1][2]) * inv,
        ],
        [
            (m[1][0] * m[2][1] - m[1][1] * m[2][0]) * inv,
            (m[0][1] * m[2][0] - m[0][0] * m[2][1]) * inv,
            (m[0][0] * m[1][1] - m[0][1] * m[1][0]) * inv,
        ],
    ]
}

/// RGB (linear, this primary set and white) to XYZ, the standard construction.
fn rgb_to_xyz(r: (f64, f64), g: (f64, f64), b: (f64, f64), w: (f64, f64)) -> [[f64; 3]; 3] {
    let col = |(x, y): (f64, f64)| [x / y, 1.0, (1.0 - x - y) / y];
    let (cr, cg, cb) = (col(r), col(g), col(b));
    let prim = [[cr[0], cg[0], cb[0]], [cr[1], cg[1], cb[1]], [cr[2], cg[2], cb[2]]];
    let wxyz = col(w);
    let inv = inverse3(&prim);
    let s: Vec<f64> = (0..3).map(|i| (0..3).map(|j| inv[i][j] * wxyz[j]).sum()).collect();
    let mut m = prim;
    for row in &mut m {
        for (j, cell) in row.iter_mut().enumerate() {
            *cell *= s[j];
        }
    }
    m
}

/// Linear P22 light (white at 9300 K or D65) to linear sRGB (D65), without chromatic adaptation: a
/// 9300 K monitor looks bluish next to D65 content, as it did.
pub fn p22_to_srgb(white_d65: bool) -> [[f32; 4]; 3] { p22_to(white_d65, false) }

/// The primaries of BT.2020 (HDR10's) and of sRGB; both whites are D65.
pub const BT2020: [(f64, f64); 3] = [(0.708, 0.292), (0.170, 0.797), (0.131, 0.046)];
const SRGB: [(f64, f64); 3] = [(0.64, 0.33), (0.30, 0.60), (0.15, 0.06)];

/// Linear P22 light to the linear light of sRGB's primaries or BT.2020's, as `p22_to_srgb`. The P22
/// gamut lies inside BT.2020's, so no colour of the tube is clipped there.
pub fn p22_to(white_d65: bool, bt2020: bool) -> [[f32; 4]; 3] {
    let white = if white_d65 { WHITE_D65 } else { WHITE_9300 };
    let p22 = rgb_to_xyz(P22_R, P22_G, P22_B, white);
    let [r, g, b] = if bt2020 { BT2020 } else { SRGB };
    let srgb = rgb_to_xyz(r, g, b, WHITE_D65);
    let m = mul3(&inverse3(&srgb), &p22);
    let mut out = [[0.0f32; 4]; 3];
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = m[i][j] as f32;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn p22_white_maps_to_white_or_a_bluish_white() {
        let d65 = p22_to_srgb(true);
        for row in &d65 {
            let sum: f32 = row[..3].iter().sum();
            assert!((sum - 1.0).abs() < 1e-3, "D65 P22 white is sRGB white: {row:?}");
        }
        let cold = p22_to_srgb(false);
        let white: Vec<f32> = cold.iter().map(|row| row[..3].iter().sum()).collect();
        assert!(white[2] > white[0] && white[2] > 1.0, "9300 K white has more blue than red: {white:?}");
        // The sRGB matrix inverted against itself is the identity.
        let srgb = rgb_to_xyz((0.64, 0.33), (0.30, 0.60), (0.15, 0.06), WHITE_D65);
        let id = mul3(&inverse3(&srgb), &srgb);
        for (i, row) in id.iter().enumerate() {
            for (j, v) in row.iter().enumerate() {
                assert!((v - if i == j { 1.0 } else { 0.0 }).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn a_frame_s_light_is_shared_out_or_pulsed() {
        let m = Monitor::default();
        let t = Timing { host_dt_s: 1.0 / 120.0, virtual_dt_s: 1.0 / 60.0, new_frame: true };
        assert_eq!(emission_weight(&m, t), 1.0, "integrated: every host frame shows the frame's light");
        assert_eq!(emission_weight(&m, Timing { new_frame: false, ..t }), 1.0);
        let physical = Monitor { integrate_persistence: false, ..Monitor::default() };
        assert!((emission_weight(&physical, t) - 2.0).abs() < 1e-5, "a pulse carries the whole virtual period's light");
        assert_eq!(emission_weight(&physical, Timing { new_frame: false, ..t }), 0.0);
    }

    #[test]
    fn the_video_path_widens_with_the_spot() {
        let t = Timing { host_dt_s: 1.0 / 60.0, virtual_dt_s: 1.0 / 60.0, new_frame: true };
        let at = |m: &Monitor| globals(m, [0.0, 0.0], [1440.0, 1080.0], [720, 540], 2, [720, 1080], [180, 135], t, Output::Sdr);
        let sharp = at(&Monitor::default());
        assert!((sharp.amp_sigma_px - 0.55).abs() < 0.01 && !wide_video_path(&sharp), "the default spot: three scan pixels each side");
        let soft = at(&Monitor { focus: 3.0, ..Monitor::default() });
        assert!(soft.amp_sigma_px > 1.0 && wide_video_path(&soft), "a defocused spot takes the wide kernel");
        assert!(7.5 - 0.5 > 3.72 * soft.amp_sigma_px, "which holds it");
    }

    #[test]
    fn mask_coverage_and_auto_strength() {
        let m = Monitor::default();
        let a = mask_mean_transmission(&m);
        assert!((0.04..0.08).contains(&a), "a black-matrix tube passes a few percent per gun: {a}");
        let t = Timing { host_dt_s: 1.0 / 60.0, virtual_dt_s: 1.0 / 60.0, new_frame: true };
        let g = globals(&m, [0.0, 0.0], [1280.0, 960.0], [640, 480], 2, [1280, 960], [320, 240], t, Output::Sdr);
        assert_eq!(g.mask_strength, 0.0, "1.3 px per triad: the mask is unresolvable, auto turns it off");
        let g4k = globals(&m, [0.0, 0.0], [3840.0, 2880.0], [640, 480], 2, [3840, 2880], [960, 720], t, Output::Sdr);
        assert!(g4k.mask_strength > 0.0, "3.9 px per triad: the lattice shows");
        assert!((g.spot_sigma_mm - 0.1189).abs() < 1e-3);
        assert_eq!(g.as_bytes().len(), std::mem::size_of::<Globals>());
        assert!((g.glow_sigma_px - ((2.0f32 / 1.5).powi(2) - 0.25).sqrt()).abs() < 1e-4, "a glow texel is 1.5 mm of glass");
        assert_eq!(g.glow_uv, [0.5, 0.5], "a glow image twice the size the mode needs holds the picture in its first half");
        let odd = globals(&m, [0.0, 0.0], [1444.0, 1080.0], [722, 540], 2, [722, 1080], [181, 135], t, Output::Sdr);
        assert_eq!(odd.glow_uv, [722.0 / 724.0, 1.0], "181 texels hold 724 scan pixels, of which the picture is 722");
    }

    #[test]
    fn an_hdr_output_keeps_the_p22_gamut_and_fits_the_mask_under_its_peak() {
        let wide = p22_to(false, true);
        assert!(wide.iter().all(|row| row[..3].iter().all(|&v| v >= 0.0)), "P22 lies inside BT.2020: {wide:?}");
        for row in &p22_to(true, true) {
            assert!((row[..3].iter().sum::<f32>() - 1.0).abs() < 1e-3, "D65 white stays white: {row:?}");
        }
        let m = Monitor::default();
        let t = Timing { host_dt_s: 1.0 / 60.0, virtual_dt_s: 1.0 / 60.0, new_frame: true };
        let hdr = Output::Hdr { white_nits: 200.0, peak_nits: 1000.0 };
        let sdr = globals(&m, [0.0, 0.0], [2880.0, 2160.0], [720, 540], 2, [720, 2160], [720, 540], t, Output::Sdr);
        let g = globals(&m, [0.0, 0.0], [2880.0, 2160.0], [720, 540], 2, [720, 2160], [720, 540], t, hdr);
        assert_eq!((sdr.exposure, sdr.pq_scale, sdr.mask_strength), (1.0, 0.0, 0.5));
        assert!((g.exposure - 0.2).abs() < 1e-6 && (g.pq_scale - 0.1).abs() < 1e-6);
        // The brightest pixel of a full white: a dot's share of the pixel over the mean, at this strength.
        let footprint = (270.0f32 / 2880.0) * (202.5 / 2160.0);
        let gain = (std::f32::consts::PI * 0.035 * 0.035 / footprint).min(1.0) / g.mask_mean;
        let peak = g.exposure * (1.0 + g.mask_strength * (gain - 1.0));
        assert!(g.mask_strength > sdr.mask_strength && (peak - 1.0).abs() < 1e-3, "strength {} puts the dots at the peak: {peak}", g.mask_strength);
        let small = globals(&m, [0.0, 0.0], [1440.0, 1080.0], [720, 540], 2, [720, 1080], [360, 270], t, hdr);
        assert_eq!(small.mask_strength, 0.0, "an unresolvable lattice stays off in HDR too");
        assert_eq!((std::mem::offset_of!(Globals, glow_uv), std::mem::offset_of!(Globals, p22_to_output), std::mem::offset_of!(Globals, mask_table)), (136, 144, 192), "std140: a vec2 on 8 bytes, the vec4s on 16");
        // The table's scale: at 4K a pixel holds at most one dot (0.44 of it covered), and a lit dot's
        // texel shows the gain the HDR rule above counts on.
        assert!((1.0 / g.mask_table[3] - 1.05 * 0.437).abs() < 0.01, "peak share {}", 1.0 / g.mask_table[3]);
        assert!((g.mask_table[2] / 1.05 - g.mask_strength * gain).abs() < 0.02 * gain, "a covered dot's gain");
    }

    #[test]
    fn the_tube_is_sized_to_the_mode_at_one_line_pitch() {
        let m = Monitor::default();
        assert_eq!(m.picture_mm([640, 480]), [240.0, 180.0], "the Commodore 1960's active area at 480 lines");
        assert_eq!(m.picture_mm([720, 540]), [270.0, 202.5], "4:3 at 540 lines");
        assert_eq!(m.picture_mm([960, 540]), [360.0, 202.5], "16:9");
        let h = Monitor::havoc();
        let mm = h.picture_mm([640, 360]);
        assert!((mm[1] - 190.8).abs() < 1e-3 && (mm[0] / mm[1] - 16.0 / 9.0).abs() < 1e-6, "H.A.V.O.C.'s picture is as wide as its mode, in square pixels: {mm:?}");
        assert!(!wide_video_path(&globals(&h, [0.0; 2], [1920.0, 1080.0], [640, 360], 1, [640, 1080], [160, 90], Timing { host_dt_s: 1.0 / 60.0, virtual_dt_s: 1.0 / 60.0, new_frame: true }, Output::Sdr)), "its softer video still fits the short kernel");
        let t = Timing { host_dt_s: 1.0 / 60.0, virtual_dt_s: 1.0 / 60.0, new_frame: true };
        let narrow = globals(&m, [0.0, 0.0], [1440.0, 1080.0], [720, 540], 2, [1440, 1080], [360, 270], t, Output::Sdr);
        let wide = globals(&m, [0.0, 0.0], [2580.0, 1080.0], [1290, 540], 2, [2580, 1080], [645, 270], t, Output::Sdr);
        assert_eq!(narrow.amp_sigma_px, wide.amp_sigma_px, "the spot covers the same scan pixels at any width");
        assert_eq!(narrow.mask_strength, wide.mask_strength);
        assert!((narrow.glow_sigma_px - wide.glow_sigma_px).abs() < 1e-4);
    }
}
