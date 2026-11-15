//! The mixer the audio device's callback owns: eight SIDs driven by the game's effects engine, and the
//! soundtrack. Everything runs on the audio clock: the engine ticks every 960 samples (50 Hz, as the
//! C64's timer interrupt ticked it), so what is heard does not depend on the host's frame pacing.
//!
//! The game thread talks to it through two queues: effect events and scene cancels over a lock-free
//! ring (`Msg`), and the rare change of recording over a channel (`MusicCmd`). A new recording waits
//! while the playing one fades out for a second, as on the C64.
use std::sync::mpsc::{Receiver, Sender, channel};

use havoc::audio::{AudioEvent, EffectsEngine, SID_COUNT, SidBus, VideoStandard};

use crate::chip::SidChip;
use crate::music::Feed;
use crate::spsc::{Consumer, Producer, ring};

pub const OUT_HZ: u32 = 48_000;
/// One tick of the effects engine: 20 ms.
pub const SAMPLES_PER_TICK: usize = OUT_HZ as usize / 50;
/// The C64 Ultimate's stereo split: chips 0-3 play on the left, 4-7 on the right (an effect in the
/// middle takes one of each). A little of each side reaches the other, as heavens mixes its pool, so a
/// one-sided effect is not silent in one ear on headphones.
const PAN_NEAR: f32 = 0.85;
const PAN_FAR: f32 = 0.35;
/// A chip's sample to the mix. The effects swing a small part of a chip's range (an 8580 voice at
/// the patches' levels peaks near a twentieth of full scale), so this lifts the loudest of them, the
/// explosions, to about 0.7 and the guns to about 0.3; a pile-up goes into the soft clip.
const CHIP_GAIN: f32 = 1.2 / 32_768.0;
/// The length of a recording's fade-out when another takes over.
const FADE_FRAMES: u32 = OUT_HZ;

/// What the game thread sends for the next engine tick.
#[derive(Clone, Copy, Default)]
pub enum Msg {
    #[default]
    None,
    Effect(AudioEvent),
    /// A scenic crossing ended: its long effects stop (`EffectsEngine::cancel_scene_effects`).
    CancelScene,
}

/// A change of recording.
pub enum MusicCmd {
    /// Fade the playing recording out, then play this one.
    Play(Feed),
    /// Fade the playing recording out.
    Stop,
}

/// The chips as the engine's bus (on the heap: an emulated chip is a large structure).
struct Chips(Vec<Box<SidChip>>);

impl SidBus for Chips {
    fn write(&mut self, sid: u8, reg: u8, value: u8) {
        if let Some(chip) = self.0.get_mut(sid as usize) {
            chip.write(reg, value);
        }
    }
}

pub struct Mixer {
    engine: EffectsEngine,
    chips: Chips,
    events: Consumer<Msg>,
    music_cmds: Receiver<MusicCmd>,
    music: Option<Feed>,
    /// The recording waiting for the fade (`Some(None)`: silence waits).
    next_music: Option<Option<Feed>>,
    /// Frames of fade-out left (0: not fading).
    fade: u32,
    /// Samples until the engine's next tick.
    until_tick: usize,
    scratch: Vec<i16>,
    pub sfx_gain: f32,
    pub music_gain: f32,
    /// Engine ticks so far, and frames the music ring could not supply.
    pub ticks: u64,
    pub music_starved: u64,
}

/// The game thread's ends of the mixer's queues.
pub struct Remote {
    pub events: Producer<Msg>,
    pub music: Sender<MusicCmd>,
}

impl Mixer {
    pub fn new() -> (Mixer, Remote) {
        let (producer, events) = ring::<Msg>(256);
        let (music, music_cmds) = channel();
        let mut chips = Chips((0..SID_COUNT).map(|_| Box::new(SidChip::new(OUT_HZ))).collect());
        let mut engine = EffectsEngine::new(VideoStandard::Pal);
        engine.reset(&mut chips);
        let mixer = Mixer {
            engine,
            chips,
            events,
            music_cmds,
            music: None,
            next_music: None,
            fade: 0,
            until_tick: 0,
            scratch: Vec::new(),
            sfx_gain: 1.0,
            music_gain: 0.5,
            ticks: 0,
            music_starved: 0,
        };
        (mixer, Remote { events: producer, music })
    }

    fn tick(&mut self) {
        while let Some(msg) = self.events.pop() {
            match msg {
                Msg::None => {}
                Msg::Effect(event) => {
                    self.engine.queue(event);
                }
                Msg::CancelScene => self.engine.cancel_scene_effects(),
            }
        }
        self.engine.tick(&mut self.chips);
        self.ticks += 1;
    }

    fn take_music_commands(&mut self) {
        while let Ok(cmd) = self.music_cmds.try_recv() {
            let next = match cmd {
                MusicCmd::Play(feed) => Some(feed),
                MusicCmd::Stop => None,
            };
            if self.music.is_none() {
                self.music = next;
                (self.next_music, self.fade) = (None, 0);
            } else {
                self.next_music = Some(next);
                if self.fade == 0 {
                    self.fade = FADE_FRAMES;
                }
            }
        }
    }

    /// Renders the next `out.len()` frames.
    pub fn render(&mut self, out: &mut [[f32; 2]]) {
        self.take_music_commands();
        out.fill([0.0, 0.0]);
        let mut done = 0;
        while done < out.len() {
            if self.until_tick == 0 {
                self.tick();
                self.until_tick = SAMPLES_PER_TICK;
            }
            let n = self.until_tick.min(out.len() - done);
            let block = &mut out[done..done + n];
            self.scratch.resize(n, 0);
            for (i, chip) in self.chips.0.iter_mut().enumerate() {
                chip.render(&mut self.scratch);
                let (near, far) = (PAN_NEAR * CHIP_GAIN * self.sfx_gain, PAN_FAR * CHIP_GAIN * self.sfx_gain);
                let (left, right) = if i < SID_COUNT / 2 { (near, far) } else { (far, near) };
                for (frame, &s) in block.iter_mut().zip(&self.scratch) {
                    frame[0] += s as f32 * left;
                    frame[1] += s as f32 * right;
                }
            }
            done += n;
            self.until_tick -= n;
        }
        for frame in out.iter_mut() {
            if let Some(feed) = &mut self.music {
                let gain = self.music_gain * if self.fade > 0 { self.fade as f32 / FADE_FRAMES as f32 } else { 1.0 };
                match feed.frames.pop() {
                    Some(m) => {
                        frame[0] += m[0] * gain;
                        frame[1] += m[1] * gain;
                    }
                    None => self.music_starved += 1,
                }
                if self.fade > 0 {
                    self.fade -= 1;
                    if self.fade == 0 {
                        self.music = self.next_music.take().flatten();
                    }
                }
            }
            *frame = [soft_clip(frame[0]), soft_clip(frame[1])];
        }
        if let Some(feed) = &self.music {
            feed.top_up();
        }
        if let Some(Some(feed)) = &self.next_music {
            feed.top_up();
        }
    }
}

/// Linear to +-0.8, then a soft shoulder that never reaches +-1.
fn soft_clip(x: f32) -> f32 {
    let a = x.abs();
    if a <= 0.8 { x } else { x.signum() * (0.8 + 0.2 * (1.0 - (-(a - 0.8) / 0.2).exp())) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use havoc::audio::{EFFECT_COUNT, Effect};

    fn energy(frames: &[[f32; 2]]) -> (f32, f32) {
        let sum = |c: usize| (frames.iter().map(|f| f[c] * f[c]).sum::<f32>() / frames.len() as f32).sqrt();
        (sum(0), sum(1))
    }

    /// Every effect of the game's bank is heard, on the side its pan asks for, and nothing clips hard.
    #[test]
    fn every_effect_sounds_on_its_side() {
        let mut directional = 0;
        for id in 0..EFFECT_COUNT as u8 {
            let effect = Effect::from_id(id).unwrap();
            let mut sides = Vec::new();
            for pan in [-100i8, 0, 100] {
                let (mut mixer, mut remote) = Mixer::new();
                assert!(remote.events.push(Msg::Effect(AudioEvent { effect, pan })));
                let mut out = vec![[0.0f32; 2]; OUT_HZ as usize / 2];
                mixer.render(&mut out);
                let (l, r) = energy(&out);
                let peak = out.iter().map(|f| f[0].abs().max(f[1].abs())).fold(0.0f32, f32::max);
                assert!(peak > 0.12, "effect {id} at pan {pan} is loud enough to hear over the music: peak {peak}");
                assert!(out.iter().all(|f| f[0].abs() < 1.0 && f[1].abs() < 1.0), "effect {id} stays under full scale");
                sides.push((l, r));
            }
            let (left, centre, right) = (sides[0], sides[1], sides[2]);
            assert!(centre.0 < centre.1 * 2.0 && centre.1 < centre.0 * 2.0, "effect {id} in the middle plays on both sides: {centre:?}");
            // The cinematic effects (the bomb, the great explosions) take both sides wherever they are.
            if effect.is_cinematic() {
                continue;
            }
            assert!(left.0 > left.1 * 1.5, "effect {id} panned left: {left:?}");
            assert!(right.1 > right.0 * 1.5, "effect {id} panned right: {right:?}");
            directional += 1;
        }
        assert!(directional >= EFFECT_COUNT - 3);
    }

    #[test]
    fn the_engine_ticks_fifty_times_a_second_whatever_the_block_size() {
        let (mut mixer, _remote) = Mixer::new();
        let mut out = vec![[0.0f32; 2]; 777];
        let mut frames = 0;
        while frames < OUT_HZ as usize {
            mixer.render(&mut out);
            frames += out.len();
        }
        assert_eq!(mixer.ticks, frames.div_ceil(SAMPLES_PER_TICK) as u64);
        assert!(energy(&out).0 < 1e-3, "nothing queued, nothing heard");
    }

    /// A recording plays at once when nothing does, and takes over from another after its fade.
    #[test]
    fn a_new_recording_waits_for_the_fade() {
        let tone = |level: f32| {
            let (mut p, c) = ring::<[f32; 2]>(OUT_HZ as usize * 4);
            while p.push([level, level]) {}
            Feed::local(c)
        };
        let (mut mixer, remote) = Mixer::new();
        // The chips' power-on settling is not this test's subject.
        (mixer.music_gain, mixer.sfx_gain) = (1.0, 0.0);
        remote.music.send(MusicCmd::Play(tone(0.25))).unwrap();
        let mut out = vec![[0.0f32; 2]; 4800];
        mixer.render(&mut out);
        assert!((out[100][0] - 0.25).abs() < 0.01, "the first recording starts at once");
        remote.music.send(MusicCmd::Play(tone(0.5))).unwrap();
        mixer.render(&mut out);
        assert!(out[4799][0] < 0.25 && out[4799][0] > 0.2, "fading: {}", out[4799][0]);
        let mut rest = vec![[0.0f32; 2]; OUT_HZ as usize];
        mixer.render(&mut rest);
        assert!((rest[OUT_HZ as usize - 1][0] - 0.5).abs() < 0.01, "the second recording after a second");
        remote.music.send(MusicCmd::Stop).unwrap();
        mixer.render(&mut rest);
        mixer.render(&mut out);
        assert!(out[4799][0].abs() < 1e-3, "stopped after the fade");
    }
}
