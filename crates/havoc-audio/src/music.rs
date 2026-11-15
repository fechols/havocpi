//! Music: the soundtrack's recordings (Ogg Vorbis, `assets/music/*.ogg`, made from the originals by
//! `tools/music.py`), decoded by symphonia on a thread
//! of their own into a ring of 48 kHz stereo frames the mixer drains. The decoder parks when the ring is full and the
//! mixer wakes it when the ring falls below half, so the refill never waits on a timer (an offline mixer
//! running many times faster than real time is fed as well as the device). A cue loops until stopped;
//! stopping fades the ring out on the mixer's side by detaching it.
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{JoinHandle, Thread};

use symphonia::core::audio::GenericAudioBufferRef;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, SeekMode, SeekTo, TrackType};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::Time;

use crate::mixer::OUT_HZ;
use crate::spsc::{Consumer, Producer, ring};

/// Frames the ring holds ahead of the mixer: a second (512 KB), so a decoder thread scheduled late on a
/// small machine, or an offline mixer running fifty times faster than real time, still finds frames.
const RING_FRAMES: usize = OUT_HZ as usize;
/// The decoder's longest park without a wake-up (a safety net; the mixer wakes it on demand).
const PARK: std::time::Duration = std::time::Duration::from_millis(20);

/// The mixer's end of a playing recording: the ring of 48 kHz stereo frames and the decoder thread to
/// wake when the ring runs low.
pub struct Feed {
    pub frames: Consumer<[f32; 2]>,
    pub decoder: Thread,
}

impl Feed {
    /// A feed from a ring filled by the calling thread (tests and tools).
    pub fn local(frames: Consumer<[f32; 2]>) -> Feed { Feed { frames, decoder: std::thread::current() } }

    /// Wakes the decoder when the ring is below half full.
    pub fn top_up(&self) {
        if self.frames.len() < self.frames.capacity() / 2 {
            self.decoder.unpark();
        }
    }
}

/// A playing recording: the decoder thread and its stop flag. Dropping it stops the thread.
pub struct Music {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<Result<(), String>>>,
    pub path: PathBuf,
}

impl Music {
    /// Starts decoding `path` (looping when `looping`) and returns the handle and the mixer's feed.
    pub fn start(path: &Path, looping: bool) -> Result<(Music, Feed), String> {
        let (producer, consumer) = ring::<[f32; 2]>(RING_FRAMES);
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let file = path.to_path_buf();
        // Open before spawning so a bad file fails here.
        let mut stream = Stream::open(&file)?;
        let thread = std::thread::Builder::new()
            .name("havoc-music".into())
            .spawn(move || stream.run(producer, looping, &flag))
            .map_err(|e| e.to_string())?;
        let decoder = thread.thread().clone();
        Ok((Music { stop, thread: Some(thread), path: path.to_path_buf() }, Feed { frames: consumer, decoder }))
    }

    pub fn stop(&mut self) -> Result<(), String> {
        self.stop.store(true, Ordering::Relaxed);
        match self.thread.take() {
            Some(t) => {
                t.thread().unpark();
                t.join().map_err(|_| "music thread panicked".to_string())?
            }
            None => Ok(()),
        }
    }
}

impl Drop for Music {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

struct Stream {
    reader: Box<dyn symphonia::core::formats::FormatReader>,
    decoder: Box<dyn symphonia::core::codecs::audio::AudioDecoder>,
    track_id: u32,
    rate: u32,
    channels: usize,
    /// Resampling position for sources not at 48 kHz (linear interpolation).
    position: f64,
    previous: [f32; 2],
    decoded: Vec<f32>,
}

impl Stream {
    fn open(path: &Path) -> Result<Stream, String> {
        let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mss = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());
        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }
        let reader = symphonia::default::get_probe()
            .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let track = reader.default_track(TrackType::Audio).ok_or_else(|| format!("{}: no audio track", path.display()))?;
        let params = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or_else(|| format!("{}: no audio codec parameters", path.display()))?;
        let decoder = symphonia::default::get_codecs().make_audio_decoder(params, &AudioDecoderOptions::default()).map_err(|e| format!("{}: {e}", path.display()))?;
        let rate = params.sample_rate.unwrap_or(OUT_HZ);
        let channels = params.channels.as_ref().map_or(2, |c| c.count().max(1));
        Ok(Stream { track_id: track.id, reader, decoder, rate, channels, position: 0.0, previous: [0.0, 0.0], decoded: Vec::new() })
    }

    /// Decodes until stopped (or the end, when not looping), pushing frames as the ring takes them.
    fn run(&mut self, mut out: Producer<[f32; 2]>, looping: bool, stop: &AtomicBool) -> Result<(), String> {
        let mut pending: std::collections::VecDeque<[f32; 2]> = std::collections::VecDeque::new();
        loop {
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            // Drain what we have into the ring; park when it is full until the mixer wakes us.
            while let Some(frame) = pending.front().copied() {
                if out.push(frame) {
                    pending.pop_front();
                } else {
                    break;
                }
            }
            if !pending.is_empty() {
                std::thread::park_timeout(PARK);
                continue;
            }
            let packet = match self.reader.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => {
                    if !looping {
                        return Ok(());
                    }
                    self.reader
                        .seek(SeekMode::Accurate, SeekTo::Time { time: Time::default(), track_id: Some(self.track_id) })
                        .map_err(|e| e.to_string())?;
                    self.decoder.reset();
                    continue;
                }
                Err(Error::ResetRequired) => {
                    self.decoder.reset();
                    continue;
                }
                Err(e) => return Err(e.to_string()),
            };
            if packet.track_id != self.track_id {
                continue;
            }
            let buffer: GenericAudioBufferRef<'_> = match self.decoder.decode(&packet) {
                Ok(buffer) => buffer,
                Err(Error::DecodeError(_)) => continue,
                Err(e) => return Err(e.to_string()),
            };
            self.decoded.clear();
            buffer.copy_to_vec_interleaved::<f32>(&mut self.decoded);
            let channels = self.channels.max(1);
            for frame in self.decoded.chunks(channels) {
                let stereo = if frame.len() >= 2 { [frame[0], frame[1]] } else { [frame[0], frame[0]] };
                if self.rate == OUT_HZ {
                    pending.push_back(stereo);
                } else {
                    // Linear resampling to 48 kHz: emit output frames while the position is inside this
                    // source frame.
                    let step = self.rate as f64 / OUT_HZ as f64;
                    while self.position < 1.0 {
                        let t = self.position as f32;
                        pending.push_back([self.previous[0] + (stereo[0] - self.previous[0]) * t, self.previous[1] + (stereo[1] - self.previous[1]) * t]);
                        self.position += step;
                    }
                    self.position -= 1.0;
                    self.previous = stereo;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A recording of the soundtrack decodes to 48 kHz stereo frames that are not silence, and a
    /// looping one keeps the ring fed.
    #[test]
    fn a_recording_streams_through_the_ring() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/music/Mission Failed.ogg");
        let (mut music, mut feed) = Music::start(&path, true).unwrap();
        let mut frames = Vec::with_capacity(96_000);
        let start = std::time::Instant::now();
        while frames.len() < 96_000 && start.elapsed().as_secs() < 20 {
            match feed.frames.pop() {
                Some(f) => {
                    frames.push(f);
                    feed.top_up();
                }
                None => {
                    feed.decoder.unpark();
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
            }
        }
        assert_eq!(frames.len(), 96_000, "two seconds of frames");
        let peak = frames.iter().map(|f| f[0].abs().max(f[1].abs())).fold(0.0f32, f32::max);
        assert!(peak > 0.02 && peak <= 1.0, "the recording came through at level: {peak}");
        music.stop().unwrap();
    }
}
