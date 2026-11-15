//! One emulated SID: `resid-rs` clocked by the samples asked of it.
use resid::{ChipModel, SamplingMethod, Sid};

/// The chips run at the PAL C64's clock, which the effects engine's PAL note table is tuned to and
/// whose 50 Hz frame is the engine's tick.
pub const SID_CLOCK_HZ: u32 = 985_248;

pub struct SidChip {
    sid: Sid,
}

impl SidChip {
    /// An 8580 with its filter, sampled by linear interpolation: the resampling methods build a table
    /// of megabytes per chip and cost more than a Raspberry Pi has for eight of them.
    pub fn new(sample_rate: u32) -> SidChip {
        let mut sid = Sid::new(ChipModel::Mos8580);
        sid.set_sampling_parameters(SamplingMethod::Interpolate, SID_CLOCK_HZ, sample_rate);
        sid.enable_filter(true);
        sid.enable_external_filter(true);
        SidChip { sid }
    }

    pub fn write(&mut self, reg: u8, value: u8) { self.sid.write(reg, value); }

    /// Fills `out` with the next samples, clocking the chip exactly as far as they reach.
    pub fn render(&mut self, out: &mut [i16]) {
        let mut filled = 0;
        while filled < out.len() {
            let (written, _left) = self.sid.sample(1 << 30, &mut out[filled..], 1);
            if written == 0 {
                break;
            }
            filled += written;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gated_voice_sounds_and_a_silent_chip_stays_quiet() {
        let mut chip = SidChip::new(48_000);
        let mut quiet = vec![0i16; 4800];
        chip.render(&mut quiet);
        let swing = |s: &[i16]| *s.iter().max().unwrap() as i32 - *s.iter().min().unwrap() as i32;
        assert!(swing(&quiet[2400..]) < 64, "no voice is gated");
        // Voice 1: about 440 Hz at the PAL clock, sawtooth, instant attack, full sustain, full volume.
        for (reg, value) in [(0u8, 0x25u8), (1, 0x1d), (5, 0x00), (6, 0xf0), (24, 0x0f), (4, 0x21)] {
            chip.write(reg, value);
        }
        let mut loud = vec![0i16; 4800];
        chip.render(&mut loud);
        assert!(swing(&loud[2400..]) > 2000, "the sawtooth is audible: {}", swing(&loud[2400..]));
    }
}
