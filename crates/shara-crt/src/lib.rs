//! The presenter: draws the virtual card's frames (`shara_gsp::Frame`, the card's commands) on the GPU and
//! shows them through Vulkan. The card's frame, its bitmap store and its palette live on the GPU; one
//! render pass draws each frame's commands as quads (`card`, docs/a2410.md). Three tiers show the frame:
//! **Off**, the frame's pixels fitted to the window by whole numbers; **Crt**, the physical model of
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
pub mod card;
pub mod gpu;
pub mod model;
pub mod monitor;

use shara_gsp::Frame;

pub use gpu::{CrtError, PresentMode, PresentReport};
pub use model::Monitor;
pub use monitor::{Lean, MonitorRt};

/// Which pass graph shows the frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    /// The card's frame as it is, integer-scaled: accessibility and pixel review.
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

    /// Draws a new card frame on the GPU and shows it (and presents it, when windowed). Every frame a
    /// card hands over must be presented, in order (`CrtError::Card` otherwise); presenting one again
    /// only repeats its picture. A minimized window shows nothing (`PresentReport::hidden`): the frame is
    /// not applied then, and is presented again when the window is back.
    pub fn present(&mut self, frame: &Frame) -> Result<PresentReport, CrtError> { self.gpu.present(Some(frame)) }

    /// Draws again: the same card frame at a new host refresh (the picture is the same;
    /// in the physical persistence mode a repeat is dark).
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
    use shara_gsp::frame::fnv1a;
    use shara_gsp::fuzz::{Rng, load_random, scribble};
    use shara_gsp::op::{ImageKind, OverlayKind, Protect, triangle_covers, zoom_source};
    use shara_gsp::pixel::{effective_alpha, mix};
    use shara_gsp::{Gsp, Mode, Ppop, Rect, png::crc32};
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
            compiled, 33,
            "fullscreen.vert, card.vert, card, off, off_hdr, decode, decode_wide, beam_lut, tone_lut, mask_lut, beam, beam_hdr, beam_light, downsample, blur, composite, composite_hdr, show;              the monitor's: mon_fullscreen.vert, its ten passes and their four cheaper ones"
        );
    }

    #[test]
    fn shader_constants_match_the_rust_side() {
        use shara_gsp::op::{FLAG_BLEND, FLAG_SCAN, FLAG_TRANSPARENT};
        let frag = include_str!("../shaders/card.frag");
        let vert = include_str!("../shaders/card.vert");
        let constant = |text: &str, name: &str| -> u32 {
            let line = text.lines().find(|l| l.starts_with(&format!("const uint {name} = "))).unwrap_or_else(|| panic!("{name} in the card's shaders"));
            line.rsplit(' ').next().unwrap().trim_end_matches(';').trim_end_matches('u').parse().unwrap()
        };
        assert_eq!((constant(frag, "KIND_FILL"), constant(frag, "KIND_EXPAND"), constant(frag, "KIND_ZOOM")), (ImageKind::Fill as u32, ImageKind::Expand as u32, ImageKind::Zoom as u32));
        assert_eq!(constant(frag, "KIND_TRI"), ImageKind::Triangle as u32);
        assert_eq!((OverlayKind::Fill as u32, OverlayKind::Expand as u32), (ImageKind::Fill as u32, ImageKind::Expand as u32), "overlay commands are drawn as their image kinds");
        assert_eq!((constant(frag, "FLAG_TRANSPARENT"), constant(frag, "FLAG_BLEND"), constant(frag, "FLAG_SCAN"), constant(vert, "FLAG_SCAN")), (FLAG_TRANSPARENT, FLAG_BLEND, FLAG_SCAN, FLAG_SCAN));
        assert!(frag.contains("a & 4095u") && frag.contains("(a >> 12) & 4095u") && frag.contains("a >> 24"), "store_byte addresses a 4096 x 4096 layer");
        assert_eq!((card::STORE_WIDTH, card::STORE_ROWS), (4096, 4096));
        let globals = include_str!("../shaders/globals.glsl");
        assert!(globals.contains(&format!("const float LUT_COLUMNS = {}.0;", gpu::LUT_WIDTH / 4)), "the weight table is four blocks of LUT_COLUMNS");
        assert!(globals.contains(&format!("const float TONE_SIZE = {}.0;", gpu::TONE_WIDTH)), "the sRGB code table has TONE_SIZE texels");
        assert!(globals.contains(&format!("const vec2 MASK_SIZE = vec2({}.0, {}.0);", gpu::MASK_SIZE.0, gpu::MASK_SIZE.1)), "the mask's table has MASK_SIZE texels");
    }

    /// The reference picture of a card's frames (tests only: the CPU model of what `card.frag` draws): the
    /// scan-out as RGB, and for every scan pixel how many blends lie on it since it was last replaced
    /// (the GPU's eight-bit blend may round each one a step away from `pixel::mix`).
    struct Reference {
        store: Vec<u8>,
        rgb: Vec<[u8; 3]>,
        blends: Vec<u8>,
        /// The protected bit of every scan pixel (`Protect`).
        protected: Vec<bool>,
    }

    impl Reference {
        fn new() -> Reference { Reference { store: Vec::new(), rgb: Vec::new(), blends: Vec::new(), protected: Vec::new() } }

        fn byte(&self, a: u32) -> u8 { self.store[a as usize] }

        fn draw(&mut self, f: &Frame) {
            for u in &f.uploads {
                let end = u.base as usize + u.bytes.len();
                if self.store.len() < end {
                    self.store.resize(end, 0);
                }
                self.store[u.base as usize..end].copy_from_slice(&u.bytes);
            }
            let (w, h, aspect) = (f.mode.overlay_width as i32, f.mode.height as i32, f.mode.pixel_aspect as i32);
            self.rgb = vec![f.palette[0]; (w * h) as usize];
            self.blends = vec![0; (w * h) as usize];
            self.protected = vec![false; (w * h) as usize];
            for c in &f.image_cmds {
                for y in c.rect.y..c.rect.bottom().min(h) {
                    for x in c.rect.x..c.rect.right() {
                        let (lx, ly) = (c.sx + x - c.rect.x, c.sy + y - c.rect.y);
                        let (index, at) = match c.kind {
                            ImageKind::Fill => (c.fcolor, (lx, ly)),
                            ImageKind::Triangle if triangle_covers(&c.tri, x, y) => (c.fcolor, (lx, ly)),
                            ImageKind::Triangle => continue,
                            ImageKind::Blit => (self.byte(c.base + ly as u32 * c.pitch + lx as u32), (lx, ly)),
                            ImageKind::Expand => {
                                let bits = self.byte(c.base + ly as u32 * c.pitch + lx as u32 / 8);
                                (if bits & (0x80 >> (lx & 7)) != 0 { c.fcolor } else { c.bcolor }, (lx, ly))
                            }
                            ImageKind::Zoom => match zoom_source(c, x, y) {
                                Some((fx, fy)) => (self.byte(c.base + fy * c.pitch + fx), (fx as i32, fy as i32)),
                                None => continue,
                            },
                        };
                        if c.transparent && index == 0 {
                            continue;
                        }
                        let alpha = match c.ppop {
                            Ppop::Replace => None,
                            Ppop::Blend => {
                                let map = if c.abase != 0 && c.kind != ImageKind::Expand { self.byte(c.abase + at.1 as u32 * c.apitch + at.0 as u32) } else { 255 };
                                Some(effective_alpha(c.alpha, map))
                            }
                        };
                        if alpha == Some(0) {
                            continue;
                        }
                        let colour = f.palette[index as usize];
                        for sx in x * aspect..((x + 1) * aspect).min(w) {
                            let i = (y * w + sx) as usize;
                            match alpha {
                                None if c.protect == Protect::Respect && self.protected[i] => {}
                                None => {
                                    (self.rgb[i], self.blends[i]) = (colour, 0);
                                    self.protected[i] |= c.protect == Protect::Set;
                                }
                                Some(a) => {
                                    let d = self.rgb[i];
                                    self.rgb[i] = [mix(colour[0], d[0], a), mix(colour[1], d[1], a), mix(colour[2], d[2], a)];
                                    self.blends[i] = self.blends[i].saturating_add(1);
                                }
                            }
                        }
                    }
                }
            }
            for c in &f.overlay_cmds {
                let colour = f.overlay_palette[c.value as usize - 1];
                for y in c.rect.y..c.rect.bottom() {
                    for x in c.rect.x..c.rect.right() {
                        let (bx, by) = (c.sx + (x - c.rect.x) as u32, c.sy + (y - c.rect.y) as u32);
                        let set = c.kind == OverlayKind::Fill || self.byte(c.base + by * c.pitch + bx / 8) & (0x80 >> (bx & 7)) != 0;
                        if set {
                            let i = (y * w + x) as usize;
                            (self.rgb[i], self.blends[i]) = (colour, 0);
                        }
                    }
                }
            }
        }

        /// Compares the GPU's picture with the reference: exact where nothing blended, within one step
        /// per blend elsewhere. Returns the number of pixels that differ at all.
        fn check(&self, got: &[[u8; 3]], width: usize, what: &str) -> usize {
            assert_eq!(got.len(), self.rgb.len(), "{what}: the picture's size");
            let mut inexact = 0;
            for (i, (g, want)) in got.iter().zip(&self.rgb).enumerate() {
                let off = (0..3).map(|k| g[k].abs_diff(want[k])).max().unwrap();
                assert!(off <= self.blends[i], "{what}: scan pixel ({}, {}) is {g:?}, the reference {want:?} after {} blend(s)", i % width, i / width, self.blends[i]);
                inexact += (off > 0) as usize;
            }
            inexact
        }
    }

    /// Presents the card's pending frame on a headless Off-tier presenter of the scan-out's size and
    /// returns the frame and its picture.
    fn show(p: &mut Presenter, g: &mut Gsp) -> (Frame, Vec<[u8; 3]>) {
        let f = g.take_frame();
        p.present(&f).unwrap();
        (f, picture(p))
    }

    fn picture(p: &mut Presenter) -> Vec<[u8; 3]> { p.read_back().unwrap().chunks_exact(4).map(|c| [c[0], c[1], c[2]]).collect() }

    fn headless(mode: Mode) -> Presenter { Presenter::new_headless(&config(Tier::Off), (mode.overlay_width as u32, mode.height as u32)).unwrap() }

    fn entry(i: u8) -> [u8; 3] { [i, 255 - i, i.wrapping_mul(7)] }

    fn test_palette(gsp: &mut Gsp) {
        for i in 0..=255u8 {
            gsp.set_palet_entry(i, entry(i));
        }
        gsp.set_overlay_lut([[255, 255, 255], [255, 200, 64], [24, 24, 40]]);
    }

    /// Triangles fill the pixels `triangle_covers` names, in wide pixels, clipped to their window; a
    /// protected pixel keeps its colour under `Protect::Respect` and takes any other command's.
    #[test]
    fn triangles_and_protected_pixels_draw_as_the_reference_says() {
        if !gpu_tests_enabled() {
            eprintln!("skipped: SHARA_GPU_TESTS=0");
            return;
        }
        let _turn = turn();
        let mode = Mode::HAVOC;
        let mut p = headless(mode);
        let mut g = Gsp::new(mode);
        test_palette(&mut g);
        let mut reference = Reference::new();
        let mut rng = Rng(0x4841_564f);
        for round in 0..6 {
            g.begin_frame();
            let (px, py, pw, ph) = Mode::HAVOC_PICTURE;
            g.env.clip = Rect::new(0, 0, mode.width as u32, mode.height as u32);
            g.env.origin = (0, 0);
            g.fill_rect_color(Rect::new(0, 0, mode.width as u32, mode.height as u32), 14);
            g.env.clip = Rect::new(px, py, pw, ph);
            g.env.origin = (px + round, py - round);
            // Quarter pixels, so centres also land exactly on edges.
            let mut coordinate = |span: u32, far: bool| if far { rng.below(64_000) as f32 / 4.0 - 8000.0 } else { rng.below(span * 4 + 160) as f32 / 4.0 - 20.0 };
            for i in 0..220u32 {
                let far = i % 23 == 0;
                let v = [(); 3].map(|_| (coordinate(pw, far), coordinate(ph, far)));
                let protect = match i % 7 {
                    0 | 1 => Protect::Set,
                    2..=4 => Protect::Respect,
                    _ => Protect::Keep,
                };
                g.fill_triangle(v, 1 + (i % 250) as u8, protect);
            }
            // Slivers and shared edges: a fan around one point leaves no gap and no pixel drawn twice.
            let fan = [(20.25, 20.0), (150.5, 31.75), (140.0, 170.3), (15.0, 190.0), (2.6, 100.5)];
            for i in 0..fan.len() {
                g.fill_triangle([(80.5, 100.25), fan[i], fan[(i + 1) % fan.len()]], 200 + i as u8, Protect::Respect);
            }
            g.overlay_fill(Rect::new(101, 90, 1, 1), 1);
            let (f, got) = show(&mut p, &mut g);
            assert!(f.image_cmds.iter().filter(|c| c.kind == ImageKind::Triangle).count() > 150, "most of the triangles reach the window");
            reference.draw(&f);
            assert_eq!(reference.check(&got, mode.overlay_width as usize, "triangles"), 0, "round {round}: no blend, so the picture is exact");
            assert!(reference.protected.iter().any(|&b| b) && reference.protected.iter().any(|&b| !b));
        }
        assert_eq!(p.validation_messages(), 0);
    }

    /// The Off tier shows exactly what docs/a2410.md says: each image pixel in its palette colour, two
    /// scan pixels wide, the overlay over it at the scan clock, palette entry 0 where nothing was drawn.
    #[test]
    fn the_off_tier_shows_the_frame_exactly() {
        if !gpu_tests_enabled() {
            eprintln!("skipped: SHARA_GPU_TESTS=0");
            return;
        }
        let _turn = turn();
        let mut gsp = Gsp::new(Mode::VGA_WIDE);
        test_palette(&mut gsp);
        gsp.begin_frame();
        for y in 0..400i32 {
            gsp.fill_rect_color(Rect::new(0, y, 310, 1), (y % 256) as u8);
        }
        gsp.fill_rect_color(Rect::new(40, 40, 100, 50), 7);
        gsp.overlay_fill(Rect::new(0, 0, 640, 12), 3);
        let font = gsp.system_font();
        gsp.overlay_text(&font, 4, 2, "GPU", 1);
        gsp.overlay_fill(Rect::new(601, 470, 39, 10), 2);
        let frame = gsp.take_frame();
        let config = config(Tier::Off);
        let mut presenter = Presenter::new_headless(&config, (640, 480)).unwrap();
        presenter.present(&frame).unwrap();
        eprintln!("device: {}", presenter.device_name());
        let got = picture(&mut presenter);
        assert_eq!(got.len(), 640 * 480);
        let px = |x: usize, y: usize| got[y * 640 + x];
        let expected = [
            ((0, 0), [24, 24, 40]),         // the overlay bar (colour 3)
            ((4, 2), [24, 24, 40]),         // a 0 bit of the 'G' leaves the bar
            ((5, 2), [255, 255, 255]),      // a 1 bit of the 'G' (colour 1)
            ((100, 100), entry(100)),       // image row 100
            ((100, 60), entry(7)),          // image pixel (50, 60): the colour-7 rectangle
            ((79, 60), entry(60)),          // image pixel (39, 60), left of it
            ((80, 60), entry(7)),           // image pixel (40, 60): two scan pixels wide
            ((619, 300), entry(44)),        // image pixel (309, 300), the last drawn column
            ((620, 300), entry(0)),         // image pixel (310, 300), never drawn: entry 0
            ((100, 450), entry(0)),         // below the last drawn row
            ((600, 475), entry(0)),         // one scan pixel left of the overlay box
            ((601, 475), [255, 200, 64]),   // the overlay box (colour 2) starts on an odd scan pixel
            ((639, 479), [255, 200, 64]),
        ];
        for ((x, y), want) in expected {
            assert_eq!(px(x, y), want, "scan pixel ({x}, {y}) on {}", presenter.device_name());
        }
        let mut reference = Reference::new();
        reference.draw(&frame);
        assert_eq!(reference.check(&got, 640, "the test frame"), 0);
        assert_eq!(presenter.validation_messages(), 0, "validation layer complained");
        let mut small = Presenter::new_headless(&config, (800, 500)).unwrap();
        small.present(&frame).unwrap();
        let rgba = small.read_back().unwrap();
        assert_eq!(rgba.len(), 800 * 500 * 4);
        assert_eq!(&rgba[..4], &[0, 0, 0, 255], "letterbox is black");
        assert_eq!(small.validation_messages(), 0);
    }

    /// The 540-line family on the GPU: an odd scan width (645 image pixels, 1290 scan pixels) and a mode
    /// switch that keeps the bitmap store while the frame takes the new size.
    #[test]
    fn the_540_line_modes_show_and_switch_live() {
        if !gpu_tests_enabled() {
            eprintln!("skipped: SHARA_GPU_TESTS=0");
            return;
        }
        let _turn = turn();
        let mut gsp = Gsp::new(Mode::wide540(360));
        for i in 0..8u8 {
            gsp.set_palet_entry(i, [i * 30, 255 - i * 30, 100]);
        }
        let colour = |i: u8| [i * 30, 255 - i * 30, 100];
        let sprite = gsp.load_bitmap8(&[5; 16], 4, 4, 4);
        gsp.fill_rect_color(Rect::new(0, 0, 1024, 1024), 1);
        gsp.bitblt(sprite, 0, 0, 4, 4, 10, 10);
        gsp.overlay_fill(Rect::new(716, 536, 4, 4), 2);
        let mut p = headless(Mode::wide540(360));
        let (_, got) = show(&mut p, &mut gsp);
        let amber = [255, 200, 64];
        assert_eq!((got[0], got[11 * 720 + 21], got[539 * 720 + 719], got[539 * 720 + 715]), (colour(1), colour(5), amber, colour(1)));

        gsp.begin_frame();
        gsp.set_mode(Mode::wide540(645));
        gsp.bitblt(sprite, 0, 0, 4, 4, 600, 20);
        gsp.overlay_fill(Rect::new(1286, 530, 4, 10), 2);
        p.resize((1290, 540));
        let (_, got) = show(&mut p, &mut gsp);
        assert_eq!(got.len(), 1290 * 540);
        assert_eq!(got[0], colour(0), "a frame is a whole picture: nothing of the last one is left");
        assert_eq!(got[21 * 1290 + 1201], colour(5), "the store survived the switch: the sprite blits again");
        assert_eq!((got[539 * 1290 + 1289], got[539 * 1290 + 1285]), (amber, colour(0)), "the last scan pixel of an odd-width row");
        assert_eq!(p.validation_messages(), 0, "validation layer complained");
    }

    /// The operations as the card draws them, pixel by pixel against hand-written expectations (and so the
    /// reference the fuzz tests trust): clip window and origin, transparency, source clipping, expansion
    /// and text, zoom, blends with and without alpha maps, and the overlay over all of it.
    #[test]
    fn the_card_draws_as_tiga_says() {
        if !gpu_tests_enabled() {
            eprintln!("skipped: SHARA_GPU_TESTS=0");
            return;
        }
        let _turn = turn();
        let mode = Mode::VGA_WIDE;
        let mut p = headless(mode);
        let mut g = Gsp::new(mode);
        test_palette(&mut g);
        g.set_palet_entry(1, [255, 255, 255]);
        g.set_palet_entry(2, [0, 0, 0]);
        // Image pixel (x, y) of a picture, as its first scan pixel's colour.
        let at = |v: &[[u8; 3]], x: usize, y: usize| v[y * 640 + 2 * x];
        let mut reference = Reference::new();

        // Fills: the clip window and the origin; a transparent fill of the key colour draws nothing.
        g.env.clip = Rect::new(10, 10, 20, 20);
        g.env.origin = (5, 5);
        g.fill_rect_color(Rect::new(0, 0, 100, 100), 7);
        g.env.clip = Rect::new(0, 0, 1024, 1024);
        g.env.origin = (0, 0);
        g.env.transparent = true;
        g.fill_rect_color(Rect::new(12, 12, 4, 4), 0);
        // A transparent sprite, clipped by its own bitmap: the key colour shows what is under it.
        let sprite = g.load_bitmap8(&[0u8, 9, 9, 0, 9, 0, 0, 9], 4, 4, 2);
        g.bitblt(sprite, -1, 0, 6, 2, 50, 50);
        g.env.transparent = false;
        g.bitblt(sprite, 0, 0, 4, 2, 60, 50);
        // Expansion: 1 bits the foreground, 0 bits the background; text through the system font.
        let bits = g.load_bitmap1(&[0b1010_0000u8], 1, 3, 1);
        (g.env.fcolor, g.env.bcolor) = (5, 6);
        g.expand_blit(bits, 0, 0, 3, 1, 70, 50);
        let font = g.system_font();
        g.env.bcolor = 0;
        g.env.transparent = true;
        g.text_out(&font, 80, 50, "I");
        // Zoom: 2 x 1 onto 4 x 2, each source pixel twice across and twice down; transparency is off.
        let pair = g.load_bitmap8(&[0u8, 9], 2, 2, 1);
        g.zoom_rect(pair, Rect::new(0, 0, 2, 1), Rect::new(100, 50, 4, 2));
        // Blends: white over black at 128; black over white at 64 through a map of 255 and 0.
        g.env.transparent = false;
        g.fill_rect_color(Rect::new(120, 50, 4, 1), 2);
        g.fill_rect_color(Rect::new(130, 50, 2, 1), 1);
        (g.env.ppop, g.env.alpha) = (Ppop::Blend, 128);
        g.fill_rect_color(Rect::new(121, 50, 2, 1), 1);
        let map = g.load_bitmap8(&[255u8, 0], 2, 2, 1);
        g.env.alpha = 64;
        g.fill_alpha(map, 0, 0, 2, 1, 130, 50, 2);
        (g.env.ppop, g.env.alpha) = (Ppop::Replace, 255);
        // The overlay: over the image, at scan pixels.
        g.overlay_fill(Rect::new(41, 20, 1, 1), 2);
        let (f, v) = show(&mut p, &mut g);
        reference.draw(&f);
        reference.check(&v, 640, "the operations");
        assert_eq!((at(&v, 9, 15), at(&v, 10, 15), at(&v, 29, 29), at(&v, 30, 29), at(&v, 15, 9)), (entry(0), entry(7), entry(7), entry(0), entry(0)), "the fill is clipped to (10, 10)..(30, 30)");
        assert_eq!(at(&v, 13, 13), entry(7), "the key colour draws nothing");
        assert_eq!([at(&v, 50, 50), at(&v, 51, 50), at(&v, 52, 50), at(&v, 53, 50), at(&v, 54, 50)], [entry(0), entry(0), entry(9), entry(9), entry(0)], "source column -1 does not exist: the sprite lands at 51");
        assert_eq!([at(&v, 51, 51), at(&v, 52, 51), at(&v, 54, 51)], [entry(9), entry(0), entry(9)]);
        assert_eq!([at(&v, 60, 50), at(&v, 61, 50)], [entry(0), entry(9)], "opaque: entry 0 is drawn (and is the clear colour)");
        assert_eq!([at(&v, 70, 50), at(&v, 71, 50), at(&v, 72, 50), at(&v, 73, 50)], [entry(5), entry(6), entry(5), entry(0)]);
        let glyph_row: Vec<bool> = (0..8).map(|k| at(&v, 80 + k, 53) == entry(5)).collect();
        assert!(glyph_row.iter().any(|&b| b) && !glyph_row.iter().all(|&b| b), "the I has a stem");
        assert_eq!([at(&v, 100, 50), at(&v, 101, 50), at(&v, 102, 50), at(&v, 103, 51), at(&v, 104, 50)], [entry(0), entry(0), entry(9), entry(9), entry(0)]);
        let near = |got: [u8; 3], want: u8| got.iter().all(|&c| c.abs_diff(want) <= 1);
        assert_eq!((at(&v, 120, 50), at(&v, 123, 50)), ([0, 0, 0], [0, 0, 0]));
        assert!(near(at(&v, 121, 50), 128) && near(at(&v, 122, 50), 128), "white at 128 over black: {:?}", at(&v, 121, 50));
        assert!(near(at(&v, 130, 50), 191), "black at 64 over white: {:?}", at(&v, 130, 50));
        assert_eq!(at(&v, 131, 50), [255, 255, 255], "the map's 0 leaves the pixel alone");
        assert_eq!((v[20 * 640 + 40], v[20 * 640 + 41], v[20 * 640 + 42]), (entry(7), [255, 200, 64], entry(7)), "one scan pixel of overlay: half an image pixel");
        assert_eq!(p.validation_messages(), 0, "validation layer complained");
    }

    #[test]
    fn the_crt_tier_renders_cleanly_and_keeps_the_picture_bright() {
        if !gpu_tests_enabled() {
            eprintln!("skipped: SHARA_GPU_TESTS=0");
            return;
        }
        let _turn = turn();
        let mut gsp = Gsp::new(Mode::VGA_WIDE);
        gsp.set_palet_entry(1, [255, 255, 255]);
        gsp.begin_frame();
        gsp.fill_rect_color(Rect::new(0, 0, 320, 480), 1);
        let first = gsp.take_frame();
        gsp.begin_frame();
        gsp.fill_rect_color(Rect::new(0, 0, 320, 480), 1);
        let second = gsp.take_frame();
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
        let mut gsp = Gsp::new(Mode::HAVOC);
        gsp.set_palet_entry(1, [255, 255, 255]);
        let (w, h) = (Mode::HAVOC.overlay_width as u32, Mode::HAVOC.height as u32);
        let mut white = || {
            gsp.begin_frame();
            gsp.fill_rect_color(Rect::new(0, 0, w, h), 1);
            gsp.take_frame()
        };
        let (first, second) = (white(), white());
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
        let mode = Mode::fit(4, 3);
        let mut gsp = Gsp::new(mode);
        gsp.set_palet_entry(1, [56, 56, 56]);
        gsp.begin_frame();
        gsp.fill_rect_color(Rect::new(0, 0, mode.width as u32, mode.height as u32), 1);
        // The mask (on by itself at this scale) is left out: the strip is too narrow to average it.
        let mut config = config(Tier::Crt);
        config.monitor.mask_strength = Some(0.0);
        let mut presenter = Presenter::new_headless(&config, (1440, 1080)).unwrap();
        presenter.present(&gsp.take_frame()).unwrap();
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
        let mode = Mode::fit(4, 3);
        let (w, h) = (2880usize, 2160usize);
        let mut gsp = Gsp::new(mode);
        test_palette(&mut gsp);
        // A grey dark enough that its lit dots stay under the shoulder.
        gsp.set_palet_entry(1, [80, 80, 80]);
        gsp.begin_frame();
        gsp.fill_rect_color(Rect::new(0, 0, mode.width as u32, mode.height as u32), 1);
        for i in 0..32u32 {
            gsp.fill_rect_color(Rect::new((i * 8) as i32, 60, 8, 200), (i * 8 + 2) as u8);
        }
        let frame = gsp.take_frame();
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
        let mode = Mode::fit(4, 3);
        let (w, h) = (1440usize, 1080usize);
        let field = |level: u8| {
            let mut gsp = Gsp::new(mode);
            gsp.set_palet_entry(1, [level; 3]);
            gsp.begin_frame();
            gsp.fill_rect_color(Rect::new(0, 0, mode.width as u32, mode.height as u32), 1);
            gsp.take_frame()
        };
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
            p.present(&field(level)).unwrap();
            let shot = p.read_back().unwrap();
            let linear = |v: u8| if v <= 10 { v as f64 / 255.0 / 12.92 } else { ((v as f64 / 255.0 + 0.055) / 1.055).powf(2.4) };
            assert_eq!(p.validation_messages(), 0);
            strip().map(|i| 0.2126 * linear(shot[i * 4]) + 0.7152 * linear(shot[i * 4 + 1]) + 0.0722 * linear(shot[i * 4 + 2])).sum::<f64>() / count
        };
        let hdr = |level: u8| -> (f64, f64) {
            let mut p = Presenter::new_headless(&hdr_config, (w as u32, h as u32)).unwrap();
            assert!(p.hdr());
            p.present(&field(level)).unwrap();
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
        let mut gsp = Gsp::new(mode);
        gsp.set_palet_entry(1, [255, 255, 255]);
        gsp.set_palet_entry(2, [255, 0, 0]);
        gsp.begin_frame();
        gsp.fill_rect_color(Rect::new(0, 0, mode.width as u32, mode.height as u32), 1);
        gsp.fill_rect_color(Rect::new(0, 0, mode.width as u32 / 2, mode.height as u32), 2);
        let size = (mode.overlay_width as u32, mode.height as u32);
        let mut p = Presenter::new_headless(&CrtConfig { tier: Tier::Off, ..hdr_config.clone() }, size).unwrap();
        p.present(&gsp.take_frame()).unwrap();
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
        let mode = Mode::fit(4, 3);
        let mut gsp = Gsp::new(mode);
        test_palette(&mut gsp);
        gsp.begin_frame();
        for i in 0..64u32 {
            gsp.fill_rect_color(Rect::new((i * mode.width as u32 / 64) as i32, 0, mode.width as u32 / 64 + 1, mode.height as u32), (i * 4 + 1) as u8);
        }
        let frame = gsp.take_frame();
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

    /// Hashes of the picture after frames 29, 59, 89 and 119 of the fuzz stream without blends: every
    /// device must agree, bit for bit.
    const FUZZ_PINS: [(u32, u64); 4] = [(29, 0xb194_4b45_9c19_ede2), (59, 0x138d_4f60_7976_9bf9), (89, 0x8cdc_2a8a_1a56_844d), (119, 0x019d_482f_dd1c_b8e0)];

    /// Runs the fuzz stream: 120 frames of 60 random operations each, bitmaps loaded along the way,
    /// repeats in between, every picture compared with the reference. Returns (frame, hash) at the pins'
    /// frames and the number of pixels that were not exact.
    fn fuzz(seed: u32, blends: bool) -> (Vec<(u32, u64)>, usize) {
        let mode = Mode::VGA_WIDE;
        let mut presenter = headless(mode);
        let mut gsp = Gsp::new(mode);
        let mut rng = Rng(seed);
        for i in 0..=255u8 {
            gsp.set_palet_entry(i, [rng.next_u32() as u8, rng.next_u32() as u8, rng.next_u32() as u8]);
        }
        let (mut bm8, mut bm1, mut soft) = (Vec::new(), Vec::new(), Vec::new());
        load_random(&mut gsp, &mut rng, &mut bm8, &mut bm1, &mut soft);
        let mut reference = Reference::new();
        let (mut hashes, mut inexact) = (Vec::new(), 0);
        for frame in 0..120u32 {
            gsp.begin_frame();
            if frame % 10 == 5 {
                load_random(&mut gsp, &mut rng, &mut bm8, &mut bm1, &mut soft);
            }
            scribble(&mut gsp, &mut rng, &bm8, &bm1, &soft, 60, blends);
            let (f, got) = show(&mut presenter, &mut gsp);
            if frame % 7 == 3 {
                presenter.present_repeat().unwrap();
                assert!(picture(&mut presenter) == got, "a repeat shows the same picture");
            }
            reference.draw(&f);
            inexact += reference.check(&got, 640, &format!("frame {frame} on {}", presenter.device_name()));
            if FUZZ_PINS.iter().any(|p| p.0 == frame) {
                hashes.push((frame, fnv1a(&got.concat())));
            }
        }
        assert_eq!(presenter.validation_messages(), 0, "validation layer complained");
        (hashes, inexact)
    }

    /// Random command streams over every operation and drawing environment without blends: the pictures
    /// are the reference's exactly, and their hashes the pinned ones on every device.
    #[test]
    fn every_command_stream_draws_the_pinned_pictures() {
        if !gpu_tests_enabled() {
            eprintln!("skipped: SHARA_GPU_TESTS=0");
            return;
        }
        let _turn = turn();
        let (hashes, inexact) = fuzz(0x5eed_a241, false);
        assert_eq!(inexact, 0);
        for (frame, hash) in &hashes {
            eprintln!("({frame}, 0x{hash:016x}),");
        }
        assert_eq!(hashes, FUZZ_PINS, "the fuzz pictures changed");
    }

    /// The same with blends among the operations: every pixel within one step per blend of the reference.
    #[test]
    fn every_stream_with_blends_stays_within_a_step_of_the_reference() {
        if !gpu_tests_enabled() {
            eprintln!("skipped: SHARA_GPU_TESTS=0");
            return;
        }
        let _turn = turn();
        let (_, inexact) = fuzz(0xb1e4_d022, true);
        eprintln!("{inexact} pixel(s) a step from the reference");
    }

    /// Frames apply once and in order; a new card on a used presenter starts over.
    #[test]
    fn frames_apply_once_in_order_and_a_new_card_starts_over() {
        if !gpu_tests_enabled() {
            eprintln!("skipped: SHARA_GPU_TESTS=0");
            return;
        }
        let _turn = turn();
        let mut presenter = headless(Mode::VGA_WIDE);
        assert!(matches!(presenter.present_repeat(), Err(CrtError::Headless(_))), "nothing to repeat yet");
        let mut gsp = Gsp::new(Mode::VGA_WIDE);
        test_palette(&mut gsp);
        gsp.fill_rect_color(Rect::new(0, 0, 4, 1), 5);
        let a = gsp.take_frame();
        presenter.present(&a).unwrap();
        presenter.present(&a).unwrap();
        presenter.present_repeat().unwrap();
        assert_eq!(picture(&mut presenter)[..2], [entry(5), entry(5)]);
        gsp.fill_rect_color(Rect::new(1, 0, 4, 1), 6);
        let b = gsp.take_frame();
        presenter.present(&b).unwrap();
        presenter.present(&b).unwrap();
        presenter.present_repeat().unwrap();
        assert_eq!(picture(&mut presenter)[..4], [entry(0), entry(0), entry(6), entry(6)], "the last frame's fill is gone");
        gsp.fill_rect_color(Rect::new(0, 0, 4, 1), 5);
        let _skipped = gsp.take_frame();
        gsp.fill_rect_color(Rect::new(0, 0, 4, 1), 5);
        let c = gsp.take_frame();
        assert!(matches!(presenter.present(&c), Err(CrtError::Card(_))), "a skipped frame is refused");
        let mut fresh = Gsp::new(Mode::VGA_WIDE);
        fresh.fill_rect_color(Rect::new(1, 0, 1, 1), 1);
        presenter.present(&fresh.take_frame()).unwrap();
        assert_eq!(picture(&mut presenter)[..4], [[0, 0, 0], [0, 0, 0], [255, 255, 255], [255, 255, 255]], "a new card's first frame applies, in its own palette");
        fresh.fill_rect_color(Rect::new(2, 0, 1, 1), 1);
        presenter.present(&fresh.take_frame()).unwrap();
        assert_eq!(picture(&mut presenter)[2..6], [[0, 0, 0], [0, 0, 0], [255, 255, 255], [255, 255, 255]], "the new card's frames follow on");
        gsp.fill_rect_color(Rect::new(0, 0, 4, 1), 5);
        assert!(matches!(presenter.present(&gsp.take_frame()), Err(CrtError::Card(_))), "the old card's frames no longer follow");
        assert_eq!(presenter.validation_messages(), 0);
    }

    #[test]
    fn a_failed_present_leaves_the_card_ready_to_retry() {
        if !gpu_tests_enabled() {
            eprintln!("skipped: SHARA_GPU_TESTS=0");
            return;
        }
        let _turn = turn();
        let run = |fail: bool| {
            let mut presenter = headless(Mode::VGA_WIDE);
            let mut gsp = Gsp::new(Mode::VGA_WIDE);
            let mut sprites = Vec::new();
            for k in 0..3u8 {
                // Each frame loads a bitmap and draws all of them: a frame lost or applied twice shows.
                sprites.push(gsp.load_bitmap8(&[1; 4], 2, 2, 2));
                gsp.set_palet_entry(1, [40 * (k + 1), 0, 0]);
                for (i, s) in sprites.iter().enumerate() {
                    gsp.bitblt(*s, 0, 0, 2, 2, 4 * i as i32, 0);
                }
                let f = gsp.take_frame();
                if fail && k == 1 {
                    presenter.gpu.fail_next_write = true;
                    assert!(matches!(presenter.present(&f), Err(CrtError::Card(_))));
                }
                // A failed write that left the fence reset would hang here.
                presenter.present(&f).unwrap();
            }
            (picture(&mut presenter), presenter.validation_messages())
        };
        let (clean, _) = run(false);
        let (retried, messages) = run(true);
        assert_eq!((clean[0], clean[8], clean[16], clean[24]), ([120, 0, 0], [120, 0, 0], [120, 0, 0], [0, 0, 0]));
        assert!(retried == clean, "the retried frame applied exactly once");
        assert_eq!(messages, 0);
    }

    #[test]
    fn an_overlay_expansion_reads_far_into_a_wide_bitmap() {
        if !gpu_tests_enabled() {
            eprintln!("skipped: SHARA_GPU_TESTS=0");
            return;
        }
        let _turn = turn();
        let mut presenter = headless(Mode::VGA_WIDE);
        let mut gsp = Gsp::new(Mode::VGA_WIDE);
        // One row of 80 000 bits: x = 70 003, 70 005, 70 006 and 70 008 set.
        let mut row = vec![0u8; 10_000];
        (row[8750], row[8751]) = (0b0001_0110, 0b1000_0000);
        let bm = gsp.load_bitmap1(&row, 10_000, 80_000, 1);
        gsp.overlay_expand(bm, 70_003, 0, 9, 1, 10, 20, 1);
        let (_, got) = show(&mut presenter, &mut gsp);
        let lit: Vec<bool> = got[20 * 640 + 10..20 * 640 + 19].iter().map(|&c| c == [255, 255, 255]).collect();
        assert_eq!(lit, [true, false, true, true, false, true, false, false, false]);
        assert_eq!(presenter.validation_messages(), 0);
    }

    /// The bitmap store grows by whole layers and keeps what it held: a bitmap past the first 16 MiB is
    /// read from the second layer, one loaded before the growth still draws.
    #[test]
    fn the_store_grows_across_layers_and_keeps_its_bitmaps() {
        if !gpu_tests_enabled() {
            eprintln!("skipped: SHARA_GPU_TESTS=0");
            return;
        }
        let _turn = turn();
        let mut presenter = headless(Mode::VGA_WIDE);
        let mut gsp = Gsp::new(Mode::VGA_WIDE);
        test_palette(&mut gsp);
        let early = gsp.load_bitmap8(&[3; 4], 2, 2, 2);
        gsp.bitblt(early, 0, 0, 2, 2, 0, 0);
        let (_, got) = show(&mut presenter, &mut gsp);
        assert_eq!(got[0], entry(3));
        // 4100 rows of 4096 bytes: the last rows lie in the second layer, and the rows straddle the
        // store's own (the bitmap starts a few bytes into a row).
        let (pitch, rows) = (4096u32, 4100u32);
        let mut big = vec![0u8; (pitch * rows) as usize];
        big[(pitch * (rows - 1)) as usize + 4095] = 9;
        big[(pitch * (rows - 2)) as usize] = 8;
        let big = gsp.load_bitmap8(&big, pitch, pitch, rows);
        gsp.bitblt(early, 0, 0, 2, 2, 0, 0);
        gsp.bitblt(big, 4095, rows as i32 - 1, 1, 1, 10, 0);
        gsp.bitblt(big, 0, rows as i32 - 2, 1, 1, 11, 0);
        let (_, got) = show(&mut presenter, &mut gsp);
        assert_eq!((got[0], got[20], got[22], got[24]), (entry(3), entry(9), entry(8), entry(0)));
        assert_eq!(presenter.validation_messages(), 0);
    }
}
