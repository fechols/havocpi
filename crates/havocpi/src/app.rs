//! The windowed game: SDL3 for the window, the Vulkan surface and input; a 120 Hz platform clock that
//! samples the controllers; the game's own fixed 20 ms simulation step fed from those samples, as the
//! C64's main loop feeds it; a card frame whenever the picture changed; a present every host vsync.
//!
//! The game logic still steps at the C64's 50 Hz here: the effects engine ticks on the audio clock
//! (`havoc_audio::Mixer`), and the bomb's shake on a 20 ms clock of its own that a pause does not stop.
use std::collections::VecDeque;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use havoc::assets::{AssetBank, MODEL_SIZE, SEGMENT_COUNT, SEGMENT_SIZE, Segment};
use havoc::digital::{Track, track_for_scene};
use havoc::game::{DeviceSample, FIRE, Game, Mode, PresentationEvent};
use havoc::host;
use havoc::presentation::BombEffect;
use havoc::transition::TransitionAudio;
use sdl3::event::{Event, WindowEvent};
use sdl3::gamepad::Button;
use sdl3::keyboard::{Mod, Scancode};
use shara_crt::{CrtConfig, Monitor, Presenter, Tier};
use shara_gsp::png;

use crate::audio::Audio;
use crate::draw::{self, Painter};
use crate::input::Inputs;

/// The platform clock: the controllers are sampled this often.
const PLATFORM_HZ: u64 = 120;
/// The game's simulation step and the bomb effect's tick, in milliseconds.
const STEP_MS: u64 = 20;
/// Steps the simulation runs behind the clock before time is dropped (a stall costs game time, not a
/// burst of catch-up).
const MAX_CATCH_UP_STEPS: u64 = 8;
/// The blink clock of the captions and readouts: the C64 counted its drawn frames, about nine a second.
const BLINK_MS: u64 = 110;
/// How long the splash screen stays up (fire skips it).
const SPLASH: Duration = Duration::from_millis(2500);
/// The window opens 4:3 at this share of the desktop's usable height.
const FIT: f32 = 0.85;

#[derive(Clone, Debug)]
pub struct Options {
    pub fullscreen: bool,
    /// Start in this stage (0-based) instead of at the title.
    pub stage: Option<u8>,
    pub music: bool,
    /// Quit after this long (smoke tests).
    pub seconds: Option<f64>,
    /// Before quitting, write what the window showed as a PNG.
    pub screenshot: Option<PathBuf>,
}

impl Default for Options {
    fn default() -> Self { Options { fullscreen: false, stage: None, music: true, seconds: None, screenshot: None } }
}

/// The directory holding `music/`: `HAVOC_ASSETS`, or `assets` beside the executable or any directory
/// above it, or in the working directory.
fn assets_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("HAVOC_ASSETS") {
        return Some(PathBuf::from(dir));
    }
    let exe = std::env::current_exe().ok();
    let above = exe.iter().flat_map(|p| p.ancestors().skip(1)).map(Path::to_path_buf);
    above.chain(std::env::current_dir().ok()).map(|dir| dir.join("assets")).find(|dir| dir.join("music").is_dir())
}

/// The window's size in desktop points for a usable area of `usable` points.
fn window_size(usable: (u32, u32)) -> (u32, u32) {
    let height = ((usable.1 as f32 * FIT) as u32).min((usable.0 as f32 * FIT * 0.75) as u32).max(272);
    (height * 4 / 3, height)
}

/// The recording the game asks for: the menu's choice, or the scene's.
fn wanted_track(game: &Game) -> Track {
    Track::from_id(game.menu_music_override()).unwrap_or_else(|| track_for_scene(game.music_state(), game.segment_index()))
}

pub fn run(options: &Options) -> Result<(), Box<dyn Error>> {
    let sdl = sdl3::init().map_err(|e| e.to_string())?;
    let video = sdl.video().map_err(|e| e.to_string())?;
    let usable = video.get_primary_display().and_then(|d| d.get_usable_bounds()).map(|r| (r.width(), r.height())).unwrap_or((1920, 1080));
    let (window_w, window_h) = window_size(usable);
    let mut builder = video.window("H.A.V.O.C.", window_w, window_h);
    // The display's own pixels, where the desktop is scaled.
    builder.position_centered().resizable().vulkan().high_pixel_density();
    if options.fullscreen {
        builder.fullscreen();
    }
    let mut window = builder.build().map_err(|e| e.to_string())?;
    let extensions = window.vulkan_instance_extensions().map_err(|e| e.to_string())?;
    let tier = if std::env::var("HAVOC_CRT").is_ok_and(|v| v == "off") { Tier::Off } else { Tier::Crt };
    // HAVOC_VSYNC=0 presents without waiting for the display, to measure the renderer.
    let present_mode = if std::env::var("HAVOC_VSYNC").is_ok_and(|v| v == "0") { shara_crt::PresentMode::Mailbox } else { shara_crt::PresentMode::Fifo };
    let mut config = CrtConfig { device_filter: shara_crt::device_filter_from_env(), tier, present_mode, monitor: Monitor::havoc(), ..CrtConfig::default() };
    if let Some(strength) = std::env::var("HAVOC_MASK").ok().and_then(|s| s.parse().ok()) {
        config.monitor.mask_strength = Some(strength);
    }
    let make_surface = |instance: ash::vk::Instance| {
        // SAFETY: `instance` is the live Vulkan instance the presenter just created with the extensions
        // this window asked for.
        unsafe { window.vulkan_create_surface(instance) }.map_err(|e| e.to_string())
    };
    let mut presenter = Presenter::new(&config, &extensions, &make_surface, window.size_in_pixels())?;
    println!("Vulkan device: {}", presenter.device_name());
    println!("window: {}x{} pixels", window.size_in_pixels().0, window.size_in_pixels().1);

    // The campaign, generated as the C64 build bakes it into its REU.
    let models: Vec<[u8; MODEL_SIZE]> = (0..SEGMENT_COUNT).map(host::model_bank).collect();
    let segments: Vec<[u8; SEGMENT_SIZE]> = (0..SEGMENT_COUNT).map(host::segment_bank).collect();
    for i in 0..SEGMENT_COUNT as usize {
        AssetBank::new(&models[i]).map_err(|e| format!("model bank {i}: {e:?}"))?;
        Segment::new(&segments[i]).map_err(|e| format!("segment {i}: {e:?}"))?;
    }

    let music_dir = if options.music { assets_dir().map(|dir| dir.join("music")) } else { None };
    if options.music && music_dir.is_none() {
        eprintln!("music: no assets/music directory found (set HAVOC_ASSETS); playing effects only");
    }
    let mut audio = match Audio::open(&sdl, music_dir) {
        Ok(audio) => Some(audio),
        Err(e) => {
            eprintln!("audio unavailable: {e}");
            None
        }
    };
    let mut inputs = Inputs::new(&sdl)?;
    let mut pump = sdl.event_pump().map_err(|e| e.to_string())?;
    let mut painter = Painter::new();
    let mut game = match options.stage {
        Some(stage) => Game::preview_at(stage, 0),
        None => Game::new(),
    };
    let mut bomb = BombEffect::new();
    let mut transition = TransitionAudio::new();

    let start = Instant::now();
    // The splash screen, until its time is up or fire is pressed; the game's clock starts after it.
    let mut splash = options.stage.is_none();
    let mut clock = Instant::now();
    let (mut platform_ticks, mut sim_ms, mut fx_ms) = (0u64, 0u64, 0u64);
    let mut queue: VecDeque<DeviceSample> = VecDeque::new();
    let (mut paused, mut was_paused, mut show_fps) = (false, false, false);
    let mut drawn: Option<draw::Options> = None;
    let mut dirty = true;
    // A frame the card drew that a minimized window could not show yet.
    let mut owed: Option<shara_gsp::Frame> = None;
    let (mut presents, mut presents_at_report, mut last_report, mut fps) = (0u64, 0u64, Instant::now(), 0.0f64);
    let (mut card_frames, mut card_commands, mut card_ns, mut card_timed, mut triangles_peak, mut dropped) = (0u64, 0u64, 0u64, 0u64, 0u16, 0u64);
    // GPU time of the tier's passes, summed per pass: [0] the Off tier's one pass, [1] the CRT tier's six.
    let mut tier_ns = [([0u64; 6], 0u64); 2];

    'main: loop {
        let mut toggle_pause = false;
        for event in pump.poll_iter() {
            match event {
                Event::Quit { .. } => break 'main,
                Event::KeyDown { scancode: Some(code), keymod, repeat: false, .. } => match code {
                    Scancode::Escape => break 'main,
                    Scancode::P | Scancode::Pause => toggle_pause = true,
                    Scancode::F => (show_fps, dirty) = (!show_fps, true),
                    Scancode::Y => game.toggle_story_mode(),
                    Scancode::M => game.toggle_menu_music(),
                    Scancode::Comma => game.step_menu_music(true),
                    Scancode::Period => game.step_menu_music(false),
                    Scancode::F1 => {
                        let next = if presenter.tier() == Tier::Crt { Tier::Off } else { Tier::Crt };
                        presenter.set_tier(next);
                    }
                    Scancode::F2 => {
                        let m = presenter.monitor_mut();
                        m.mask_strength = match m.mask_strength { None => Some(0.5), Some(_) => None };
                    }
                    Scancode::F3 => {
                        let m = presenter.monitor_mut();
                        m.curvature = if m.curvature > 0.0 { 0.0 } else { 1.0 };
                    }
                    Scancode::F11 => toggle_fullscreen(&mut window),
                    Scancode::Return if keymod.intersects(Mod::LALTMOD | Mod::RALTMOD) => toggle_fullscreen(&mut window),
                    _ => {}
                },
                Event::GamepadButtonDown { button: Button::Start, .. } => toggle_pause = true,
                Event::Window { win_event: WindowEvent::PixelSizeChanged(w, h), .. } => {
                    println!("window: {w}x{h} pixels");
                    presenter.resize((w.max(1) as u32, h.max(1) as u32));
                }
                ref other => inputs.handle(other),
            }
        }

        if splash {
            let sample = inputs.sample(&pump.keyboard_state(), 0);
            if start.elapsed() >= SPLASH || sample.pressed.iter().any(|p| p & FIRE != 0) {
                splash = false;
                clock = Instant::now();
            }
        }
        if !splash {
            let now_ms = clock.elapsed().as_millis() as u64;
            // Pause only has meaning while flying.
            if toggle_pause && (paused || matches!(game.mode(), Mode::Playing | Mode::Transition)) {
                (paused, dirty) = (!paused, true);
            }
            // The controllers, on the platform clock.
            let target_ticks = now_ms * PLATFORM_HZ / 1000;
            platform_ticks = platform_ticks.max(target_ticks.saturating_sub(MAX_CATCH_UP_STEPS));
            while platform_ticks < target_ticks {
                platform_ticks += 1;
                queue.push_back(inputs.sample(&pump.keyboard_state(), (platform_ticks * 1000 / PLATFORM_HZ) as u16));
            }
            // The simulation: fixed 20 ms steps, each fed the samples up to its own time.
            if paused || was_paused {
                // Held buttons and their clock stay in step without queuing gestures, and neither the
                // samples nor the missed steps replay when play resumes.
                queue.clear();
                sim_ms = now_ms;
                game.sample_paused_devices(&inputs.held(), now_ms as u16);
                was_paused = paused;
            }
            if now_ms > sim_ms + MAX_CATCH_UP_STEPS * STEP_MS {
                sim_ms = now_ms - MAX_CATCH_UP_STEPS * STEP_MS;
            }
            while !paused && now_ms - sim_ms >= STEP_MS {
                sim_ms += STEP_MS;
                while queue.front().is_some_and(|s| (sim_ms as u16).wrapping_sub(s.ms) < 0x8000) {
                    game.sample_devices(&queue.pop_front().expect("a sample is at the front"));
                }
                let stage = game.segment_index() as usize;
                game.tick(&Segment::new(&segments[stage]).expect("validated at start"), &AssetBank::new(&models[stage]).expect("validated at start"));
                dirty = true;
            }
            // The bomb's shake and flash: the C64's 50 Hz timer, pause or not.
            fx_ms = fx_ms.max(now_ms.saturating_sub(MAX_CATCH_UP_STEPS * STEP_MS));
            while now_ms - fx_ms >= STEP_MS {
                fx_ms += STEP_MS;
                bomb.tick();
            }
            // The latest effect request after catch-up, so a bomb cannot expire before it is shown.
            match game.take_presentation_event() {
                PresentationEvent::None => {}
                PresentationEvent::Bomb => bomb.trigger(),
                PresentationEvent::Hit => bomb.trigger_hit(),
                PresentationEvent::Reset => bomb.reset(),
            }
            // Sounds: the game's events, the crossing's scenery cues, and the scene's recording. The
            // events are taken whether or not there is a device to play them, so they never pile up.
            let stage = game.segment_index() as usize;
            let segment = Segment::new(&segments[stage]).expect("validated at start");
            let bridge = segment.stage_info().bridge_profile;
            let cues = transition.update(game.transition_progress().map(|(_, tick)| (bridge, tick)));
            let events = std::iter::from_fn(|| game.pop_audio()).collect::<Vec<_>>();
            if let Some(audio) = &mut audio {
                if cues.cancel {
                    audio.cancel_scene();
                }
                cues.events.into_iter().flatten().chain(events).for_each(|event| audio.effect(event));
                audio.play(wanted_track(&game));
            }

            let o = draw::Options { paused, fps_tenths: show_fps.then_some((fps * 10.0) as u16), serial: (now_ms / BLINK_MS) as u16, shake: bomb.sample() };
            dirty |= drawn != Some(o);
            if dirty && owed.is_none() {
                game.prepare_damage_feedback_frame();
                let bank = AssetBank::new(&models[stage]).expect("validated at start");
                let (frame, held) = painter.frame(&mut game, &bank, &segment, &o);
                triangles_peak = triangles_peak.max(held.triangles);
                dropped += held.dropped as u64;
                owed = Some(frame);
                (drawn, dirty) = (Some(o), false);
            }
        } else if presents == 0 {
            owed = Some(painter.splash());
        }

        // A minimized window has no surface to present to (`PresentReport::hidden`): the game and the
        // sound go on, and the frame that could not be shown is presented when the window is back (the
        // card takes its frames in order).
        let (report, fresh) = match owed.take() {
            Some(frame) => {
                let report = presenter.present(&frame)?;
                if report.hidden {
                    owed = Some(frame);
                }
                (report, true)
            }
            None => (presenter.present_repeat()?, false),
        };
        if report.hidden {
            std::thread::sleep(Duration::from_millis(10));
        } else {
            if fresh {
                card_frames += 1;
                card_commands += report.commands as u64;
                if let Some(ns) = report.card_ns {
                    card_ns += ns;
                    card_timed += 1;
                }
            }
            if report.passes > 0 {
                let (sum, n) = &mut tier_ns[(report.passes > 1) as usize];
                sum.iter_mut().zip(report.pass_ns).for_each(|(s, ns)| *s += ns);
                *n += 1;
            }
            presents += 1;
        }
        if last_report.elapsed().as_secs_f64() >= 1.0 {
            fps = (presents - presents_at_report) as f64 / last_report.elapsed().as_secs_f64();
            presents_at_report = presents;
            last_report = Instant::now();
        }
        if options.seconds.is_some_and(|s| start.elapsed() >= Duration::from_secs_f64(s)) {
            break 'main;
        }
    }

    let seconds = start.elapsed().as_secs_f64();
    println!("{presents} presents in {seconds:.1} s ({:.1} per second), {} validation messages", presents as f64 / seconds, presenter.validation_messages());
    if let Some(commands) = card_commands.checked_div(card_frames) {
        let gpu_time = if card_timed > 0 { format!(", {:.1} us of GPU time", card_ns as f64 / card_timed as f64 / 1000.0) } else { String::new() };
        println!("card: {card_frames} frames, {commands} commands a frame{gpu_time}; at most {triangles_peak} triangles, {dropped} dropped; {} gamepad(s)", inputs.gamepad_count());
    }
    for ((sum, n), names) in tier_ns.iter().zip([&["off"][..], &["decode", "downsample", "blur-h", "blur-v", "beam", "composite"][..]]) {
        if *n > 0 {
            let passes: Vec<String> = names.iter().zip(sum).map(|(name, ns)| format!("{name} {:.1}", *ns as f64 / *n as f64 / 1000.0)).collect();
            println!("passes: {} us of GPU time over {n} presents", passes.join(", "));
        }
    }
    if let Some(audio) = &audio {
        println!("{}", audio.report());
    }
    if let Some(path) = &options.screenshot {
        screenshot(&mut presenter, path)?;
    }
    Ok(())
}

/// Borderless fullscreen on the window's display (SDL3's desktop mode: no video mode change), or back.
fn toggle_fullscreen(window: &mut sdl3::video::Window) {
    let on = window.fullscreen_state() == sdl3::video::FullscreenType::Off;
    if let Err(e) = window.set_fullscreen(on) {
        eprintln!("fullscreen: {e}");
    }
}

/// Renders the card's current picture at the window's size through the live tier and monitor settings
/// and writes it as a PNG.
fn screenshot(presenter: &mut Presenter, path: &Path) -> Result<(), Box<dyn Error>> {
    let size = presenter.size();
    let rgba = presenter.capture(size)?;
    let rgb: Vec<u8> = rgba.chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, png::encode_rgb(size.0, size.1, &rgb))?;
    println!("screenshot {}x{} -> {}", size.0, size.1, path.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_opens_4_3_inside_the_desktop() {
        assert_eq!(window_size((1920, 1032)), (1169, 877));
        assert_eq!(window_size((1000, 2000)), (849, 637), "a tall desktop is limited by its width");
        assert_eq!(window_size((320, 200)), (362, 272), "never smaller than the scan-out's lines");
    }

    #[test]
    fn the_title_asks_for_its_own_recording_and_a_stage_for_its_own() {
        assert_eq!(wanted_track(&Game::new()), Track::HammondRocker);
        assert_eq!(wanted_track(&Game::preview_at(1, 0)), Track::CrystalCave);
    }
}
