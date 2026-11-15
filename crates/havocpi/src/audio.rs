//! The audio device: an SDL3 playback stream whose callback owns the mixer (eight SIDs under the game's
//! effects engine, and the soundtrack). The game thread sends effect events over a lock-free ring and
//! names the recording that should be playing; a change starts a decoder for the new recording and the
//! mixer fades the old one out first.
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use havoc::audio::AudioEvent;
use havoc::digital::Track;
use havoc_audio::mixer::{MusicCmd, Remote};
use havoc_audio::{Mixer, Msg, Music, OUT_HZ};
use sdl3::Sdl;
use sdl3::audio::{AudioCallback, AudioFormat, AudioSpec, AudioStream, AudioStreamWithCallback};

/// Counters the callback keeps (relaxed atomics: telemetry, not synchronisation).
#[derive(Default)]
struct Stats {
    callbacks: AtomicU64,
    frames: AtomicU64,
    /// Blocks whose render took longer than the block lasts: the device would have run dry.
    overruns: AtomicU64,
    max_render_us: AtomicU64,
    music_starved: AtomicU64,
}

struct Callback {
    mixer: Mixer,
    frames: Vec<[f32; 2]>,
    interleaved: Vec<f32>,
    stats: Arc<Stats>,
}

impl AudioCallback<f32> for Callback {
    fn callback(&mut self, stream: &mut AudioStream, requested: i32) {
        // `requested` counts f32 values: two per stereo frame.
        let frames = (requested.max(0) as usize).div_ceil(2);
        let start = Instant::now();
        self.frames.clear();
        self.frames.resize(frames, [0.0, 0.0]);
        self.mixer.render(&mut self.frames);
        let took = start.elapsed().as_micros() as u64;
        let s = &self.stats;
        s.callbacks.fetch_add(1, Ordering::Relaxed);
        s.frames.fetch_add(frames as u64, Ordering::Relaxed);
        if took > frames as u64 * 1_000_000 / OUT_HZ as u64 {
            s.overruns.fetch_add(1, Ordering::Relaxed);
        }
        s.max_render_us.fetch_max(took, Ordering::Relaxed);
        s.music_starved.store(self.mixer.music_starved, Ordering::Relaxed);
        self.interleaved.clear();
        for f in &self.frames {
            self.interleaved.extend_from_slice(f);
        }
        if let Err(e) = stream.put_data_f32(&self.interleaved) {
            eprintln!("audio: {e}");
        }
    }
}

/// The recording of each track, by the track's number (`Track as usize`).
const RECORDINGS: [&str; 21] = [
    "Galactic Dash",
    "Hammond Rocker",
    "Mission Failed",
    "Lowland Approach",
    "Crystal Cave",
    "Iron Canyon",
    "Canyon Gate",
    "Ashen Wastes",
    "Foundry Belt",
    "Fortress Run",
    "Storm Front",
    "Meteor Reach",
    "Carrier Coast",
    "Carrier Assault",
    "Asteroid Belt",
    "Lunar Awe",
    "Ship Graveyard",
    "Citadel Core",
    "Orbital Shipyard",
    "Space Carrier",
    "Jump Gate",
];

/// The file of `track`'s recording in the music directory.
pub fn recording(dir: &Path, track: Track) -> PathBuf { dir.join(format!("{}.ogg", RECORDINGS[track as usize])) }

pub struct Audio {
    stream: AudioStreamWithCallback<Callback>,
    remote: Remote,
    stats: Arc<Stats>,
    music_dir: Option<PathBuf>,
    /// The track that is playing (or was asked for and could not be opened), and its decoder.
    track: Option<Track>,
    music: Option<Music>,
    dropped: u32,
}

impl Audio {
    /// Opens the default playback device at 48 kHz stereo and starts the mixer. Without a music
    /// directory only the effects play.
    pub fn open(sdl: &Sdl, music_dir: Option<PathBuf>) -> Result<Audio, String> {
        let subsystem = sdl.audio().map_err(|e| e.to_string())?;
        let format = if cfg!(target_endian = "little") { AudioFormat::F32LE } else { AudioFormat::F32BE };
        let spec = AudioSpec { freq: Some(OUT_HZ as i32), channels: Some(2), format: Some(format) };
        let (mixer, remote) = Mixer::new();
        let stats = Arc::new(Stats::default());
        let callback = Callback { mixer, frames: Vec::with_capacity(4096), interleaved: Vec::with_capacity(8192), stats: stats.clone() };
        let stream = subsystem.open_playback_stream(&spec, callback).map_err(|e| e.to_string())?;
        stream.resume().map_err(|e| e.to_string())?;
        Ok(Audio { stream, remote, stats, music_dir, track: None, music: None, dropped: 0 })
    }

    fn send(&mut self, msg: Msg) {
        if !self.remote.events.push(msg) {
            self.dropped += 1;
        }
    }

    /// Queues an effect for the engine's next tick.
    pub fn effect(&mut self, event: AudioEvent) { self.send(Msg::Effect(event)); }

    /// Stops the long effects of a scenic crossing.
    pub fn cancel_scene(&mut self) { self.send(Msg::CancelScene); }

    /// Makes `track` the playing recording: nothing happens while it already is.
    pub fn play(&mut self, track: Track) {
        if self.track == Some(track) {
            return;
        }
        self.track = Some(track);
        let Some(dir) = &self.music_dir else { return };
        let path = recording(dir, track);
        let cmd = match Music::start(&path, true) {
            Ok((music, feed)) => {
                // The old decoder stops on a thread of its own: joining it must not hold up a frame.
                if let Some(old) = self.music.replace(music) {
                    std::thread::spawn(move || drop(old));
                }
                MusicCmd::Play(feed)
            }
            Err(e) => {
                eprintln!("music: {e}");
                MusicCmd::Stop
            }
        };
        let _ = self.remote.music.send(cmd);
    }

    /// One line for the log (`dropped`: events the ring could not take).
    pub fn report(&self) -> String {
        let s = &self.stats;
        let frames = s.frames.load(Ordering::Relaxed);
        format!(
            "audio: {:.1} s in {} blocks, {} overrun(s), slowest render {} us, music starved {} frame(s), {} dropped event(s)",
            frames as f64 / OUT_HZ as f64,
            s.callbacks.load(Ordering::Relaxed),
            s.overruns.load(Ordering::Relaxed),
            s.max_render_us.load(Ordering::Relaxed),
            s.music_starved.load(Ordering::Relaxed),
            self.dropped
        )
    }
}

impl Drop for Audio {
    /// The stream's own drop frees the callback before it closes the device, so the device is paused
    /// here first and a callback already running is waited for: the mixer is never freed under it.
    fn drop(&mut self) {
        let _ = self.stream.pause();
        drop(self.stream.lock());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_track_has_its_recording() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/music");
        for track in Track::ALL {
            let path = recording(&dir, track);
            assert!(path.exists(), "{track:?}: {}", path.display());
            let name = format!("{track:?}").to_lowercase();
            let file: String = RECORDINGS[track as usize].to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
            assert_eq!(name, file, "the recording is the track's own");
        }
    }
}
