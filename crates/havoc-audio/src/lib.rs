//! H.A.V.O.C.'s sound on a host: the game's own effects engine (`havoc::audio::EffectsEngine`) writing
//! the registers of eight emulated SID chips (`resid-rs`, the reSID port), and the soundtrack's
//! recordings decoded on a thread of their own. `Mixer` renders both on the audio clock.
pub mod chip;
pub mod mixer;
pub mod music;
pub mod spsc;

pub use chip::SidChip;
pub use mixer::{Mixer, Msg, OUT_HZ, SAMPLES_PER_TICK};
pub use music::{Feed, Music};
pub use spsc::{Consumer, Producer, ring};
