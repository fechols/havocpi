//! The presenter: draws each frame's picture (`frame::Frame`: a clear colour, 2D quads and a 3D world with
//! a depth buffer and shadows) on the GPU and shows it through Vulkan. Three tiers show the picture:
//! **Off**, the picture's pixels fitted to the window by whole numbers; **Crt**, the physical model of
//! a Commodore 1960 monitor (docs/crt.md): the analog video path, the electron beam integrated over the
//! pixels, glow, the shadow mask at physical scale, P22 colour and the display
//! mapping; and **Monitor**, Chopper 2's monitor (`monitor`): the tube seen through its curved glass,
//! with its yoke's errors, its dot triads, the room's light and a bezel. The crate knows nothing about
//! windows: the application creates the surface (SDL) and hands
//! it over, and a headless presenter renders to an image that can be read back: the golden hashes, the
//! PNG dumps and the tests read the GPU's pictures this way.
//!
//! Shaders are GLSL in `shaders/`, compiled by `python tools/shaders.py build` into committed SPIR-V;
//! `manifest.txt` pins their checksums and `shaders_are_current` fails when they drift.
pub mod frame;
pub mod gpu;
pub mod model;
pub mod monitor;
pub mod png;

pub use frame::{Frame, Image, Picture, Quad, World, WorldVertex, WorldView};
pub use gpu::{CrtError, PresentMode, PresentReport};
pub use model::Monitor;
pub use monitor::{Lean, MonitorRt};

/// Which pass graph shows the frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    /// The picture as it is, integer-scaled: accessibility and pixel review.
    Off,
    /// The CRT model.
    Crt,
    /// The monitor: the tube behind its curved glass, in its bezel (`monitor`; sRGB only, so the Crt tier
    /// where the output is HDR10 or the device lacks its image formats).
    Monitor,
}

/// Whether the output may be HDR10 (ten bits a channel, BT.2020 primaries, the PQ curve).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HdrMode {
    /// Eight-bit sRGB always (the default).
    Off,
    /// HDR10 when the window's surface offers it (the display and the system have HDR on); a headless
    /// presenter renders eight-bit sRGB. `shara run --hdr` selects it.
    Auto,
    /// As `Auto`, and a headless presenter renders HDR10 too (`Presenter::read_back_hdr10`; the tests).
    On,
}

/// Presenter configuration (the `display.*` and `crt.*` keys of the config file).
#[derive(Clone, Debug, PartialEq)]
pub struct CrtConfig {
    /// Enable the Khronos validation layer when it is installed (debug builds default to on).
    pub validation: bool,
    /// With `validation`, also enable synchronization validation (the tests do; slower).
    pub sync_validation: bool,
    pub present_mode: PresentMode,
    /// Off tier: scale the scan-out by whole numbers only (sharp pixels, letterboxed). The CRT tier always
    /// fills the window's fit.
    pub integer_scale: bool,
    /// Prefer the device whose name contains this text (case-insensitive), e.g. "Arc" or "AMD"; the
    /// application and the tests fill it from `device_filter_from_env`.
    pub device_filter: Option<String>,
    pub tier: Tier,
    /// The beam pass renders at the picture size times this (1..=4); 2 is the Reference quality.
    pub supersample: u32,
    pub hdr: HdrMode,
    /// HDR10: the mean luminance of a full white picture, nits (paper white).
    pub hdr_white_nits: f32,
    /// HDR10: the display's peak luminance, nits; the picture's highlights end in a shoulder below it.
    pub hdr_peak_nits: f32,
    pub monitor: Monitor,
    /// The Monitor tier's settings.
    pub monitor_rt: MonitorRt,
    /// The Monitor tier's cheaper passes (none: the full monitor).
    pub lean: Lean,
}

impl Default for CrtConfig {
    fn default() -> Self {
        CrtConfig {
            validation: cfg!(debug_assertions),
            sync_validation: false,
            present_mode: PresentMode::Fifo,
            integer_scale: true,
            device_filter: None,
            tier: Tier::Monitor,
            supersample: 1,
            hdr: HdrMode::Off,
            hdr_white_nits: 200.0,
            hdr_peak_nits: 1000.0,
            monitor: Monitor::default(),
            monitor_rt: MonitorRt::default(),
            lean: Lean::default(),
        }
    }
}

/// The device the `SHARA_GPU` environment variable names (unset or empty: any), for
/// `CrtConfig::device_filter`; `shara run`, `shara probe` and the tests all read it here.
pub fn device_filter_from_env() -> Option<String> { std::env::var("SHARA_GPU").ok().filter(|s| !s.is_empty()) }

/// A presenter: windowed (`new`) or headless (`new_headless`).
pub struct Presenter {
    gpu: gpu::Gpu,
}

impl Presenter {
    /// A presenter for a window. `instance_extensions` are the names the window system needs (SDL's
    /// `vulkan_instance_extensions`); `make_surface` creates the surface for the instance handed to it.
    pub fn new(config: &CrtConfig, instance_extensions: &[String], make_surface: gpu::SurfaceMaker<'_>, size: (u32, u32)) -> Result<Presenter, CrtError> {
        Ok(Presenter { gpu: gpu::Gpu::new(config, Some((instance_extensions, make_surface)), size)? })
    }

    /// A presenter that renders to an offscreen image of `size` pixels.
    pub fn new_headless(config: &CrtConfig, size: (u32, u32)) -> Result<Presenter, CrtError> {
        Ok(Presenter { gpu: gpu::Gpu::new(config, None, size)? })
    }

    /// The window's new size in pixels.
    pub fn resize(&mut self, size: (u32, u32)) { self.gpu.resize(size); }

    /// Draws a frame's picture on the GPU and shows it (and presents it, when windowed). A minimized
    /// window shows nothing (`PresentReport::hidden`): present the frame again when the window is back.
    pub fn present(&mut self, frame: &Frame) -> Result<PresentReport, CrtError> { self.gpu.present(Some(frame)) }

    /// Shows the last picture again at a new host refresh (in the physical persistence mode a repeat is
    /// dark).
    pub fn present_repeat(&mut self) -> Result<PresentReport, CrtError> { self.gpu.present(None) }

    /// The last rendered image as tightly packed RGBA8 (headless presenters only).
    pub fn read_back(&mut self) -> Result<Vec<u8>, CrtError> { self.gpu.read_back() }

    /// The last rendered image of a headless HDR10 presenter (`HdrMode::On`): the ten-bit PQ codes of
    /// red, green and blue.
    pub fn read_back_hdr10(&mut self) -> Result<Vec<[u16; 3]>, CrtError> { self.gpu.read_back_hdr10() }

    /// The output is HDR10.
    pub fn hdr(&self) -> bool { self.gpu.hdr() }

    /// The current picture rendered at `size` through the live tier and monitor, as RGBA8 (screenshots).
    pub fn capture(&mut self, size: (u32, u32)) -> Result<Vec<u8>, CrtError> { self.gpu.capture(size) }

    pub fn tier(&self) -> Tier { self.gpu.tier }
    /// Switches the pass graph; takes effect at the next present.
    pub fn set_tier(&mut self, tier: Tier) { self.gpu.tier = tier; }
    pub fn monitor(&self) -> &Monitor { &self.gpu.monitor }
    /// The monitor's parameters and front-panel controls; take effect at the next present.
    pub fn monitor_mut(&mut self) -> &mut Monitor { &mut self.gpu.monitor }
    pub fn monitor_rt(&self) -> &MonitorRt { &self.gpu.monitor_rt }
    /// The Monitor tier's settings; take effect at the next present.
    pub fn monitor_rt_mut(&mut self) -> &mut MonitorRt { &mut self.gpu.monitor_rt }

    pub fn device_name(&self) -> &str { self.gpu.device_name() }
    /// Validation-layer messages of severity warning or error seen so far.
    pub fn validation_messages(&self) -> u32 { self.gpu.validation_messages() }
    pub fn size(&self) -> (u32, u32) { self.gpu.size() }
}

/// Helpers for tests that need a GPU (this crate's and the application's).
pub mod testing {
    use super::{CrtConfig, Tier, device_filter_from_env};

    /// GPU tests run unless `SHARA_GPU_TESTS=0` (CI jobs without a Vulkan device; lavapipe counts as one).
    pub fn gpu_tests_enabled() -> bool { std::env::var_os("SHARA_GPU_TESTS").is_none_or(|v| v != "0") }

    /// Validation and synchronization validation on, the device `SHARA_GPU` names (as `shara run` picks
    /// it), `tier`.
    pub fn config(tier: Tier) -> CrtConfig {
        CrtConfig { validation: true, sync_validation: true, tier, device_filter: device_filter_from_env(), ..CrtConfig::default() }
    }

    /// The GPU tests take turns: several presenters created at the same moment on one device is not a
    /// case the game has, and some drivers dislike it.
    pub fn turn() -> std::sync::MutexGuard<'static, ()> {
        static GPU_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{config, gpu_tests_enabled, turn};
    use super::*;
    use crate::frame::{Image, Picture, Quad, World, WorldVertex, WorldView};
    use crate::png::crc32;
    use std::path::Path;

    #[test]
    fn shaders_are_current() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("shaders");
        let manifest = std::fs::read_to_string(dir.join("manifest.txt")).expect("shaders/manifest.txt: run `python tools/shaders.py build`");
        let mut compiled = 0;
        for line in manifest.lines().filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let (name, glsl_crc, spv_crc) = (fields[0], fields[1], fields[2]);
            let glsl = std::fs::read(dir.join(name)).unwrap();
            assert_eq!(format!("{:08x}", crc32(&glsl)), glsl_crc, "{name} changed: run `python tools/shaders.py build`");
            if spv_crc != "-" {
                let spv = std::fs::read(dir.join(format!("{name}.spv"))).unwrap();
                assert_eq!(format!("{:08x}", crc32(&spv)), spv_crc, "{name}.spv differs from the manifest");
                compiled += 1;
            }
        }
        assert_eq!(
            compiled, 36,
            "fullscreen.vert, off, off_hdr, decode, decode_wide, beam_lut, tone_lut, mask_lut, beam, beam_hdr, beam_light, downsample, blur, composite, composite_hdr, show; the picture's: quad.vert, quad, world.vert, world, shadow.vert; the monitor's: mon_fullscreen.vert, its ten passes and their four cheaper ones"
        );
    }

    #[test]
    fn shader_constants_match_the_rust_side() {
        let globals = include_str!("../shaders/globals.glsl");
        assert!(globals.contains(&format!("const float LUT_COLUMNS = {}.0;", gpu::LUT_WIDTH / 4)), "the weight table is four blocks of LUT_COLUMNS");
        assert!(globals.contains(&format!("const float TONE_SIZE = {}.0;", gpu::TONE_WIDTH)), "the sRGB code table has TONE_SIZE texels");
        assert!(globals.contains(&format!("const vec2 MASK_SIZE = vec2({}.0, {}.0);", gpu::MASK_SIZE.0, gpu::MASK_SIZE.1)), "the mask's table has MASK_SIZE texels");
        let world = include_str!("../shaders/world_globals.glsl");
        for (name, value) in [("WORLD_UNSHADOWED", WorldVertex::UNSHADOWED), ("WORLD_CAST_ONLY", WorldVertex::CAST_ONLY), ("WORLD_BACKDROP", WorldVertex::BACKDROP)] {
            assert!(world.contains(&format!("const uint {name} = {value}u;")), "{name}");
        }
    }

    fn picture(p: &mut Presenter) -> Vec<[u8; 3]> { p.read_back().unwrap().chunks_exact(4).map(|c| [c[0], c[1], c[2]]).collect() }

    const VGA: Picture = Picture { width: 640, height: 480, refresh_mhz: 60_000 };
    /// The picture the CRT tests show: 4:3 at 540 lines.
    const TUBE: Picture = Picture { width: 720, height: 540, refresh_mhz: 60_000 };

    fn headless(p: Picture) -> Presenter { Presenter::new_headless(&config(Tier::Off), (p.width, p.height)).unwrap() }

    /// A frame of one colour.
    fn field(p: Picture, rgb: [u8; 3]) -> Frame { Frame::new(p, rgb) }

    /// The Off tier shows the picture exactly: the clear colour, fills, a fill mixed over another by its
    /// alpha, and an image stretched over a rectangle (each of its texels a block of pixels); a window of
    /// another shape letterboxes it in black.
    #[test]
    fn the_off_tier_shows_the_frame_exactly() {
        if !gpu_tests_enabled() {
            eprintln!("skipped: SHARA_GPU_TESTS=0");
            return;
        }
        let _turn = turn();
        let mut frame = field(VGA, [10, 20, 30]);
        frame.under.push(Quad::fill([40.0, 40.0, 100.0, 50.0], [200, 100, 50, 255]));
        frame.over.push(Quad::fill([300.0, 0.0, 20.0, 480.0], [0, 0, 255, 255]));
        frame.over.push(Quad::fill([0.0, 200.0, 640.0, 10.0], [255, 255, 255, 128]));
        let image = Image::new(2, 2, vec![255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255]);
        frame.over.push(Quad::image([600.0, 440.0, 40.0, 40.0], &image, [255; 4]));
        let mut presenter = headless(VGA);
        presenter.present(&frame).unwrap();
        eprintln!("device: {}", presenter.device_name());
        let got = picture(&mut presenter);
        assert_eq!(got.len(), 640 * 480);
        let px = |x: usize, y: usize| got[y * 640 + x];
        for ((x, y), want) in [
            ((0, 0), [10, 20, 30]),
            ((40, 40), [200, 100, 50]),
            ((139, 89), [200, 100, 50]),
            ((140, 89), [10, 20, 30]),
            ((310, 100), [0, 0, 255]),
            ((605, 445), [255, 0, 0]),
            ((635, 445), [0, 255, 0]),
            ((605, 475), [0, 0, 255]),
            ((635, 475), [255, 255, 255]),
        ] {
            assert_eq!(px(x, y), want, "pixel ({x}, {y}) on {}", presenter.device_name());
        }
        // Half of white over the clear colour, and over the blue bar.
        let near = |a: [u8; 3], b: [u8; 3]| (0..3).all(|k| a[k].abs_diff(b[k]) <= 1);
        assert!(near(px(100, 205), [133, 138, 143]), "{:?}", px(100, 205));
        assert!(near(px(310, 205), [128, 128, 255]), "{:?}", px(310, 205));
        assert_eq!(presenter.validation_messages(), 0, "validation layer complained");
        let mut small = Presenter::new_headless(&config(Tier::Off), (800, 500)).unwrap();
        small.present(&frame).unwrap();
        let rgba = small.read_back().unwrap();
        assert_eq!(rgba.len(), 800 * 500 * 4);
        assert_eq!(&rgba[..4], &[0, 0, 0, 255], "letterbox is black");
        assert_eq!(small.validation_messages(), 0);
    }

    /// The picture takes the frame's size whenever it changes: an odd width, and a frame that brings a
    /// new size draws the whole of the new picture.
    #[test]
    fn the_picture_takes_each_frame_s_size() {
        if !gpu_tests_enabled() {
            eprintln!("skipped: SHARA_GPU_TESTS=0");
            return;
        }
        let _turn = turn();
        let image = Image::new(1, 1, vec![5, 6, 7, 255]);
        let mut p = headless(TUBE);
        let mut f = field(TUBE, [1, 2, 3]);
        f.over.push(Quad::image([10.0, 10.0, 4.0, 4.0], &image, [255; 4]));
        f.over.push(Quad::fill([716.0, 536.0, 4.0, 4.0], [255, 200, 64, 255]));
        p.present(&f).unwrap();
        let got = picture(&mut p);
        assert_eq!((got[0], got[11 * 720 + 11], got[539 * 720 + 719], got[539 * 720 + 715]), ([1, 2, 3], [5, 6, 7], [255, 200, 64], [1, 2, 3]));

        let wide = Picture { width: 1291, ..TUBE };
        let mut f = field(wide, [9, 9, 9]);
        f.over.push(Quad::image([600.0, 20.0, 4.0, 4.0], &image, [255; 4]));
        f.over.push(Quad::fill([1287.0, 530.0, 4.0, 10.0], [255, 200, 64, 255]));
        p.resize((1291, 540));
        p.present(&f).unwrap();
        let got = picture(&mut p);
        assert_eq!(got.len(), 1291 * 540);
        assert_eq!(got[0], [9, 9, 9], "a frame is a whole picture: nothing of the last one is left");
        assert_eq!(got[21 * 1291 + 601], [5, 6, 7], "the image is still on the GPU");
        assert_eq!((got[539 * 1291 + 1290], got[539 * 1291 + 1286]), ([255, 200, 64], [9, 9, 9]), "the last pixel of an odd-width row");
        assert_eq!(p.validation_messages(), 0, "validation layer complained");
    }

    /// Frames may show more images than are kept: those a frame does not show are let go, and every
    /// frame still shows its own.
    #[test]
    fn images_are_kept_and_let_go() {
        if !gpu_tests_enabled() {
            eprintln!("skipped: SHARA_GPU_TESTS=0");
            return;
        }
        let _turn = turn();
        let mut p = headless(VGA);
        for k in 0..90u8 {
            let image = Image::new(1, 1, vec![k, 255 - k, 7, 255]);
            let mut f = field(VGA, [0, 0, 0]);
            f.over.push(Quad::image([0.0, 0.0, 8.0, 8.0], &image, [255; 4]));
            p.present(&f).unwrap();
            if k % 30 == 29 {
                assert_eq!(picture(&mut p)[4 * 640 + 4], [k, 255 - k, 7], "frame {k}");
            }
        }
        assert_eq!(p.validation_messages(), 0);
    }

    #[test]
    fn the_crt_tier_renders_cleanly_and_keeps_the_picture_bright() {
        if !gpu_tests_enabled() {
            eprintln!("skipped: SHARA_GPU_TESTS=0");
            return;
        }
        let _turn = turn();
        let (first, second) = (field(VGA, [255; 3]), field(VGA, [255; 3]));
        let config = config(Tier::Crt);
        let mut presenter = Presenter::new_headless(&config, (1280, 960)).unwrap();
        presenter.present(&first).unwrap();
        presenter.present_repeat().unwrap();
        presenter.present(&second).unwrap();
        let rgba = presenter.read_back().unwrap();
        assert_eq!(rgba.len(), 1280 * 960 * 4);
        // The centre of a white field is bright; the corners are darker (vignette) but not black.
        let px = |x: usize, y: usize| &rgba[(y * 1280 + x) * 4..(y * 1280 + x) * 4 + 3];
        let centre = px(640, 480);
        let corner = px(20, 20);
        assert!(centre.iter().all(|&v| v > 180), "centre {centre:?} on {}", presenter.device_name());
        assert!(corner.iter().all(|&v| v > 60) && corner[1] < centre[1], "corner {corner:?}");
        assert_eq!(presenter.validation_messages(), 0, "validation layer complained");
        // A resize recreates the sized resources without complaint; a capture renders the live state.
        presenter.resize((900, 700));
        presenter.present_repeat().unwrap();
        assert_eq!(presenter.read_back().unwrap().len(), 900 * 700 * 4);
        let shot = presenter.capture((640, 480)).unwrap();
        assert_eq!(shot.len(), 640 * 480 * 4);
        assert!(shot[(240 * 640 + 320) * 4] > 150, "the capture shows the white field");
        presenter.set_tier(Tier::Off);
        presenter.present_repeat().unwrap();
        assert_eq!(presenter.validation_messages(), 0);
    }

    /// The Monitor tier shows a white field as a lit tube in a dark bezel, at any window size, in a
    /// capture and with its cheaper passes; switching tiers either way leaves the validation layer quiet.
    #[test]
    fn the_monitor_shows_the_picture_inside_its_bezel() {
        if !gpu_tests_enabled() {
            eprintln!("skipped: SHARA_GPU_TESTS=0");
            return;
        }
        let _turn = turn();
        let small = Picture { width: 384, height: 272, refresh_mhz: 50_000 };
        let (first, second) = (field(small, [255; 3]), field(small, [255; 3]));
        for lean in [Lean::default(), Lean::ALL] {
            let config = CrtConfig { monitor: Monitor::havoc(), monitor_rt: MonitorRt::havoc(), lean, ..config(Tier::Monitor) };
            let mut presenter = Presenter::new_headless(&config, (1280, 720)).unwrap();
            let report = presenter.present(&first).unwrap();
            assert_eq!(report.passes, 0, "nothing is timed before a slot has drawn");
            presenter.present_repeat().unwrap();
            let report = presenter.present(&second).unwrap();
            if report.passes > 0 {
                let names = &report.pass_names[..report.passes as usize];
                let expected: &[&str] = if lean == Lean::ALL { &["geo", "trace", "glow", "beam", "face"] } else { &["geo", "signal", "spot", "glow", "beam", "face"] };
                assert_eq!(names, expected);
            }
            let rgba = presenter.read_back().unwrap();
            assert_eq!(rgba.len(), 1280 * 720 * 4);
            let px = |x: usize, y: usize| &rgba[(y * 1280 + x) * 4..(y * 1280 + x) * 4 + 3];
            // The picture (384 x 272 square pixels) is in the middle of the window: 1016 wide, from x = 132.
            let mean = |x0: usize, y0: usize| {
                let mut sum = 0u32;
                for y in y0..y0 + 16 {
                    for x in x0..x0 + 16 {
                        sum += px(x, y).iter().map(|&v| v as u32).sum::<u32>();
                    }
                }
                sum as f32 / (16.0 * 16.0 * 3.0)
            };
            let (centre, beside, corner) = (mean(632, 352), mean(40, 352), mean(170, 4));
            assert!(centre > 120.0, "the tube's centre is lit: {centre} on {}", presenter.device_name());
            assert!(beside < centre * 0.5, "the window beside the tube is not the picture: {beside} against {centre}");
            assert!(corner < centre * 0.5, "the bezel's corner is not the picture: {corner} against {centre}");
            assert_eq!(presenter.validation_messages(), 0, "validation layer complained");
            presenter.resize((900, 700));
            presenter.present_repeat().unwrap();
            assert_eq!(presenter.read_back().unwrap().len(), 900 * 700 * 4);
            let shot = presenter.capture((640, 480)).unwrap();
            assert_eq!(shot.len(), 640 * 480 * 4);
            assert!(shot[(240 * 640 + 320) * 4 + 1] > 120, "the capture shows the white field");
            for tier in [Tier::Crt, Tier::Monitor, Tier::Off, Tier::Monitor] {
                presenter.set_tier(tier);
                presenter.present_repeat().unwrap();
                presenter.present_repeat().unwrap();
            }
            presenter.monitor_rt_mut().curvature = 0.0;
            presenter.monitor_rt_mut().mask = 0.0;
            presenter.present_repeat().unwrap();
            assert_eq!(presenter.validation_messages(), 0, "validation layer complained");
        }
    }

    /// A scanline's light is shared out among the rows it crosses whatever their number: a dark grey
    /// field (the sharpest spot, whose rows at 2160 take more than 1.0 of a line's mean light) is as bright
    /// at four rows a line as at two.
    #[test]
    fn the_beam_shares_a_line_out_the_same_at_every_height() {
        if !gpu_tests_enabled() {
            eprintln!("skipped: SHARA_GPU_TESTS=0");
            return;
        }
        let _turn = turn();
        // The mask (on by itself at this scale) is left out: the strip is too narrow to average it.
        let mut config = config(Tier::Crt);
        config.monitor.mask_strength = Some(0.0);
        let mut presenter = Presenter::new_headless(&config, (1440, 1080)).unwrap();
        presenter.present(&field(TUBE, [56; 3])).unwrap();
        // The mean light of a strip down the middle of the picture, in linear units.
        let mut light = |w: usize, h: usize| -> f64 {
            let shot = presenter.capture((w as u32, h as u32)).unwrap();
            let linear = |v: u8| ((v as f64 / 255.0 + 0.055) / 1.055).powf(2.4);
            let rows = h / 4..h * 3 / 4;
            let sum: f64 = rows.clone().flat_map(|y| (w / 2 - 8..w / 2 + 8).map(move |x| (x, y))).map(|(x, y)| linear(shot[(y * w + x) * 4 + 1])).sum();
            sum / (rows.len() * 16) as f64
        };
        let (two, four) = (light(1440, 1080), light(2880, 2160));
        assert!((four / two - 1.0).abs() < 0.02, "light at 1080 rows {two:.5}, at 2160 rows {four:.5}");
        assert_eq!(presenter.validation_messages(), 0);
    }

    /// Bars of 32 colours over a grey field (the CRT tests' test card).
    fn bars(p: Picture, grey: u8) -> Frame {
        let mut f = field(p, [grey; 3]);
        let w = p.width as f32 / 45.0;
        for i in 0..32u32 {
            let v = (i * 8 + 2) as u8;
            f.over.push(Quad::fill([i as f32 * w, 60.0, w, 200.0], [v, 255 - v, v.wrapping_mul(7), 255]));
        }
        f
    }

    /// The two routes to the window. A flat tube without a mask has its colours and the output's curve
    /// worked out in the beam pass and stretched over the picture; with the mask on, the composite pass
    /// works them out for every window pixel, the mask first. A mask too faint to see takes the second
    /// route and must show the first one's picture; a real mask keeps the picture's mean light.
    #[test]
    fn the_mask_s_route_shows_the_same_picture() {
        if !gpu_tests_enabled() {
            eprintln!("skipped: SHARA_GPU_TESTS=0");
            return;
        }
        let _turn = turn();
        let (w, h) = (2880usize, 2160usize);
        // A grey dark enough that its lit dots stay under the shoulder.
        let frame = bars(TUBE, 80);
        let shot = |strength: f32| -> Vec<u8> {
            let mut config = config(Tier::Crt);
            config.monitor.mask_strength = Some(strength);
            let mut p = Presenter::new_headless(&config, (w as u32, h as u32)).unwrap();
            p.present(&frame).unwrap();
            let shot = p.read_back().unwrap();
            assert_eq!(p.validation_messages(), 0, "validation layer complained");
            shot
        };
        let (plain, faint, masked) = (shot(0.0), shot(1e-6), shot(0.5));
        // (Between two columns of the field the first route interpolates the output's code and the second
        // the square root of the light: the edges of the bars differ by a few steps, the areas do not.)
        let worst = plain.iter().zip(&faint).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        let mean_off = plain.iter().zip(&faint).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / plain.len() as f64;
        assert!(worst <= 16 && mean_off < 0.25, "the composite's route differs from the stretched field by {mean_off:.3} steps on average, {worst} at worst");
        eprintln!("routes: {mean_off:.3} steps on average, {worst} at worst");
        // The grey area below the bars: the lattice shows, and averages to the picture without it.
        let linear = |v: u8| ((v as f64 / 255.0 + 0.055) / 1.055).powf(2.4);
        let area = || (h * 2 / 3..h * 5 / 6).flat_map(move |y| (w / 4..w * 3 / 4).map(move |x| (y * w + x) * 4 + 1));
        let mean = |shot: &[u8]| area().map(|i| linear(shot[i])).sum::<f64>() / area().count() as f64;
        let (lo, hi) = area().fold((255, 0), |(lo, hi), i| (lo.min(masked[i]), hi.max(masked[i])));
        assert!(hi - lo > 20, "the lattice modulates the grey: {lo}..{hi}");
        assert!((mean(&masked) / mean(&plain) - 1.0).abs() < 0.03, "mean light {:.4} under the mask, {:.4} without", mean(&masked), mean(&plain));
    }

    /// SMPTE ST 2084 both ways (tests only): a ten-bit code to nits, and nits to the code as a fraction.
    fn pq_nits(code: u16) -> f64 {
        let p = (code as f64 / 1023.0).powf(1.0 / 78.84375);
        10_000.0 * ((p - 0.8359375).max(0.0) / (18.8515625 - 18.6875 * p)).powf(1.0 / 0.1593017578125)
    }

    fn pq_code(nits: f64) -> f64 {
        let p = (nits / 10_000.0).powf(0.1593017578125);
        1023.0 * ((0.8359375 + 18.8515625 * p) / (1.0 + 18.6875 * p)).powf(78.84375)
    }

    /// The HDR10 output (headless, `HdrMode::On`). A mid grey leaves the tube with the same light as on
    /// the sRGB output, at the paper white's scale; a white keeps the highlights the sRGB output presses
    /// into its shoulder; and the Off tier shows the frame's colours at paper white in BT.2020.
    #[test]
    fn the_hdr_output_carries_the_tube_s_light_in_nits() {
        if !gpu_tests_enabled() {
            eprintln!("skipped: SHARA_GPU_TESTS=0");
            return;
        }
        let _turn = turn();
        let (w, h) = (1440usize, 1080usize);
        // A D65 tube without the mask: its grey is neutral in both outputs, and a strip averages evenly.
        let mut sdr_config = config(Tier::Crt);
        sdr_config.monitor.white_d65 = true;
        sdr_config.monitor.mask_strength = Some(0.0);
        let hdr_config = CrtConfig { hdr: HdrMode::On, hdr_white_nits: 200.0, hdr_peak_nits: 1000.0, ..sdr_config.clone() };
        let strip = move || (h / 4..h * 3 / 4).flat_map(move |y| (w / 2 - 8..w / 2 + 8).map(move |x| y * w + x));
        let count = strip().count() as f64;
        // Luminance relative to white on the sRGB output, and in nits on the HDR10 one (mean and peak).
        let sdr = |level: u8| -> f64 {
            let mut p = Presenter::new_headless(&sdr_config, (w as u32, h as u32)).unwrap();
            assert!(!p.hdr());
            p.present(&field(TUBE, [level; 3])).unwrap();
            let shot = p.read_back().unwrap();
            let linear = |v: u8| if v <= 10 { v as f64 / 255.0 / 12.92 } else { ((v as f64 / 255.0 + 0.055) / 1.055).powf(2.4) };
            assert_eq!(p.validation_messages(), 0);
            strip().map(|i| 0.2126 * linear(shot[i * 4]) + 0.7152 * linear(shot[i * 4 + 1]) + 0.0722 * linear(shot[i * 4 + 2])).sum::<f64>() / count
        };
        let hdr = |level: u8| -> (f64, f64) {
            let mut p = Presenter::new_headless(&hdr_config, (w as u32, h as u32)).unwrap();
            assert!(p.hdr());
            p.present(&field(TUBE, [level; 3])).unwrap();
            let shot = p.read_back_hdr10().unwrap();
            assert!(p.read_back().is_err(), "the ten-bit target is not RGBA8");
            assert_eq!(p.validation_messages(), 0);
            let nits = |i: usize| 0.2627 * pq_nits(shot[i][0]) + 0.6780 * pq_nits(shot[i][1]) + 0.0593 * pq_nits(shot[i][2]);
            (strip().map(nits).sum::<f64>() / count, strip().map(nits).fold(0.0, f64::max))
        };
        let (grey_sdr, (grey_hdr, _)) = (sdr(128), hdr(128));
        assert!((grey_hdr / 200.0 / grey_sdr - 1.0).abs() < 0.03, "a mid grey: {grey_sdr:.4} of white in sRGB, {grey_hdr:.2} nits in HDR10");
        let (white_sdr, (white_hdr, white_peak)) = (sdr(255), hdr(255));
        assert!((170.0..230.0).contains(&white_hdr), "a full white averages the paper white: {white_hdr:.1} nits");
        assert!(white_peak > white_hdr && white_peak < 1000.0, "the scanlines' crests lie above the mean and under the display's peak: {white_peak:.1}");
        assert!(white_hdr / 200.0 > white_sdr * 1.02, "sRGB presses the crests into its shoulder ({white_sdr:.4} of white), HDR10 keeps them ({:.4})", white_hdr / 200.0);

        // The Off tier: the frame's sRGB colours at paper white, in BT.2020 on the PQ curve.
        let mut f = field(TUBE, [255; 3]);
        f.over.push(Quad::fill([0.0, 0.0, TUBE.width as f32 / 2.0, TUBE.height as f32], [255, 0, 0, 255]));
        let size = (TUBE.width, TUBE.height);
        let mut p = Presenter::new_headless(&CrtConfig { tier: Tier::Off, ..hdr_config.clone() }, size).unwrap();
        p.present(&f).unwrap();
        let shot = p.read_back_hdr10().unwrap();
        let (red, white) = (shot[0], shot[size.0 as usize - 1]);
        let near = |got: u16, nits: f64| (got as f64 - pq_code(nits)).abs() <= 1.0;
        assert!(white.iter().all(|&c| near(c, 200.0)), "white is 200 nits a channel: {white:?}");
        assert!(near(red[0], 200.0 * 0.627404) && near(red[1], 200.0 * 0.069097) && near(red[2], 200.0 * 0.016391), "sRGB red in BT.2020: {red:?}");
        assert_eq!(p.validation_messages(), 0);
    }

    /// A measurement, not a check: the GPU time of the CRT's passes writing an sRGB picture and an HDR10
    /// one, headless at the size of the game's window (1080 x 810), for a device whose surface offers no
    /// HDR10 (`cargo test --release -p shara-crt -- --ignored --nocapture hdr10_costs`).
    #[test]
    #[ignore = "a measurement for docs/validation.md"]
    fn what_hdr10_costs_the_composite_pass() {
        let _turn = turn();
        let frame = bars(TUBE, 128);
        for hdr in [HdrMode::Off, HdrMode::On] {
            let config = CrtConfig { validation: false, sync_validation: false, hdr, ..config(Tier::Crt) };
            let mut p = Presenter::new_headless(&config, (1080, 810)).unwrap();
            p.present(&frame).unwrap();
            let (mut sum, mut n) = ([0u64; 6], 0u64);
            for i in 0..240 {
                let r = p.present_repeat().unwrap();
                if i >= 40 && r.passes == 6 {
                    (0..6).for_each(|k| sum[k] += r.pass_ns[k]);
                    n += 1;
                }
            }
            let us: Vec<String> = sum.iter().map(|&s| format!("{:.1}", s as f64 / n.max(1) as f64 / 1000.0)).collect();
            println!("{} on {}: decode, beam, downsample, blur, blur, composite = {} us over {n} presents", if p.hdr() { "HDR10" } else { "sRGB" }, p.device_name(), us.join(", "));
        }
    }

    /// A world triangle's corners, its front toward the eye at the origin, in `rgb`, with `flags`.
    fn face(out: &mut Vec<WorldVertex>, a: [f32; 3], b: [f32; 3], c: [f32; 3], rgb: [u8; 3], flags: u32) {
        let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        let n = [n[0] / l, n[1] / l, n[2] / l];
        let info = WorldVertex::info(flags, 0);
        out.extend([a, b, c].map(|pos| WorldVertex { pos, normal: n, rgba: [rgb[0], rgb[1], rgb[2], 255], info }));
    }

    /// A box's twelve faces (outward), split into the ones the eye sees and the ones it does not.
    fn cuboid(drawn: &mut Vec<WorldVertex>, cast: &mut Vec<WorldVertex>, lo: [f32; 3], hi: [f32; 3], rgb: [u8; 3]) {
        let p = |i: usize| [if i & 1 == 0 { lo[0] } else { hi[0] }, if i & 2 == 0 { lo[1] } else { hi[1] }, if i & 4 == 0 { lo[2] } else { hi[2] }];
        // Each side anticlockwise seen from outside.
        for [a, b, c, d] in [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]] {
            for (x, y, z) in [(a, b, c), (a, c, d)] {
                let (pa, pb, pc) = (p(x), p(y), p(z));
                let n = {
                    let (u, v) = ([pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]], [pc[0] - pa[0], pc[1] - pa[1], pc[2] - pa[2]]);
                    [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]]
                };
                let toward_eye = n[0] * pa[0] + n[1] * pa[1] + n[2] * pa[2] < 0.0;
                if toward_eye {
                    face(drawn, pa, pb, pc, rgb, 0);
                } else {
                    face(cast, pa, pb, pc, rgb, WorldVertex::CAST_ONLY);
                }
            }
        }
    }

    /// The 3D world draws with depth and shadows: a block floating over the ground shadows the ground
    /// under it (its own colour at the shade), the ground beside it keeps its colour, the block hides
    /// what is behind it, and the world lies between the quads under it and those over it.
    #[test]
    fn the_world_draws_with_depth_and_casts_shadows() {
        if !gpu_tests_enabled() {
            eprintln!("skipped: SHARA_GPU_TESTS=0");
            return;
        }
        let _turn = turn();
        let size = Picture { width: 640, height: 360, refresh_mhz: 60_000 };
        let mut p = headless(size);
        let view = WorldView { scale: [272.0, 239.4], centre: [320.0, 180.0], near: 8.0 };
        let project = |q: [f32; 3]| ((320.0 + q[0] * 272.0 / q[2]) as usize, (180.0 - q[1] * 239.4 / q[2]) as usize);
        let (ground, block) = ([10, 245, 70], [20, 235, 140]);
        for round in 0..3 {
            let mut f = field(size, [3, 252, 21]);
            // Under the world: a strip the world's ground hides.
            f.under.push(Quad::fill([0.0, 300.0, 640.0, 10.0], [255, 0, 0, 255]));
            let mut world = World::new(view);
            world.sun = [0.0, 1.0, 0.0];
            world.shade = 0.5;
            world.shadow_far = 3000.0;
            let (mut drawn, mut cast) = (Vec::new(), Vec::new());
            // The ground, seen from above, and a block over it.
            face(&mut drawn, [-600.0, -100.0, 120.0], [-600.0, -100.0, 900.0], [600.0, -100.0, 900.0], ground, 0);
            face(&mut drawn, [-600.0, -100.0, 120.0], [600.0, -100.0, 900.0], [600.0, -100.0, 120.0], ground, 0);
            cuboid(&mut drawn, &mut cast, [-40.0, -50.0, 260.0], [40.0, -30.0, 340.0], block);
            world.drawn = (drawn.len() / 3) as u32;
            world.cast = (cast.len() / 3) as u32;
            world.vertices = drawn;
            world.vertices.extend(cast);
            f.world = Some(world);
            // Over the world: a strip.
            f.over.push(Quad::fill([0.0, 0.0, 640.0, 10.0], [30, 225, 210, 255]));
            p.present(&f).unwrap();
            let got = picture(&mut p);
            let at = |q: [f32; 3]| {
                let (x, y) = project(q);
                got[y * 640 + x]
            };
            let half = |c: [u8; 3]| c.map(|v| (v as f32 * 0.5) as u8);
            let near = |a: [u8; 3], b: [u8; 3]| (0..3).all(|k| a[k].abs_diff(b[k]) <= 1);
            assert_eq!(at([300.0, -100.0, 300.0]), ground, "round {round}: the ground beside the block is lit");
            assert!(near(at([0.0, -100.0, 300.0]), half(ground)), "round {round}: under the block {:?}", at([0.0, -100.0, 300.0]));
            assert_eq!(at([0.0, -30.0, 300.0]), block, "the block's lit top");
            assert_eq!(got[305 * 640 + 320], ground, "the world hides the quads under it");
            assert_eq!(got[5 * 640 + 320], [30, 225, 210], "the quad over the world");
            assert_eq!(got[30 * 640 + 320], [3, 252, 21], "the clear colour where nothing is drawn");
        }
        assert_eq!(p.validation_messages(), 0);
    }

    #[test]
    fn a_failed_present_leaves_the_picture_ready_to_retry() {
        if !gpu_tests_enabled() {
            eprintln!("skipped: SHARA_GPU_TESTS=0");
            return;
        }
        let _turn = turn();
        let run = |fail: bool| {
            let mut presenter = headless(VGA);
            let mut images = Vec::new();
            for k in 0..3u8 {
                // Each frame brings an image and shows all of them.
                images.push(Image::new(1, 1, vec![40 * (k + 1), 0, 0, 255]));
                let mut f = field(VGA, [0, 0, 0]);
                for (i, image) in images.iter().enumerate() {
                    f.over.push(Quad::image([8.0 * i as f32, 0.0, 2.0, 2.0], image, [255; 4]));
                }
                if fail && k == 1 {
                    presenter.gpu.fail_next_write = true;
                    assert!(matches!(presenter.present(&f), Err(CrtError::Frame(_))));
                }
                // A failed write that left the fence reset would hang here.
                presenter.present(&f).unwrap();
            }
            (picture(&mut presenter), presenter.validation_messages())
        };
        let (clean, _) = run(false);
        let (retried, messages) = run(true);
        assert_eq!((clean[0], clean[8], clean[16], clean[24]), ([40, 0, 0], [80, 0, 0], [120, 0, 0], [0, 0, 0]));
        assert!(retried == clean, "the retried frame shows the same picture");
        assert_eq!(messages, 0);
    }
}
