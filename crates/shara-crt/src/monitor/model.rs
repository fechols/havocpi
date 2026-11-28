//! What `monitor_rt` takes from IMPACT HD's display model: the output's kind. Chopper 2 shows sRGB only;
//! HDR10 is kept as a kind so `monitor_rt.rs` stays as it is there.

/// What the last pass writes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Output {
    /// sRGB, eight bits: light 1.0 is the display's white, and the shoulder ends there.
    Sdr,
    /// HDR10 (BT.2020 primaries, the PQ curve, ten bits): a full white picture averages `white_nits`,
    /// and the shoulder ends at the display's `peak_nits`. Not used here.
    Hdr { white_nits: f32, peak_nits: f32 },
}

/// Linear sRGB light to linear BT.2020 light (both D65), rows as vec4 (w unused): ITU-R BT.2087's matrix.
pub fn srgb_to_bt2020() -> [[f32; 4]; 3] {
    [[0.627_404, 0.329_283, 0.043_313, 0.0], [0.069_097, 0.919_540, 0.011_362, 0.0], [0.016_391, 0.088_013, 0.895_595, 0.0]]
}
