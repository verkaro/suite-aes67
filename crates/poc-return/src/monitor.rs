//! What is heard: raw signed 32-bit little-endian stereo at 48 kHz, each 24-bit sample in the
//! top of its word, written to a pipe whose reader sets the pace.

use std::io::{self, Write};

use a67_send::{HIGHEST, LOWEST};

use crate::audio::{CHANNELS, FRAMES, SAMPLES};
use crate::run::{Given, samples};

/// One packet's time as written.
pub const BYTES: usize = SAMPLES * 4;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Monitor {
    /// Dry on the left, return on the right, both from the source's left channel.
    Split,
    /// Dry and return added together: silence, while the box inverts and every return is there.
    Null,
}

impl Monitor {
    pub fn named(name: &str) -> Option<Monitor> {
        match name {
            "split" => Some(Monitor::Split),
            "null" => Some(Monitor::Null),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Monitor::Split => "split",
            Monitor::Null => "null",
        }
    }

    pub fn mix(self, given: &Given) -> [u8; BYTES] {
        let dry = samples(&given.dry);
        let mut mixed = [0i32; SAMPLES];
        for f in 0..FRAMES {
            let at = f * CHANNELS;
            match self {
                Monitor::Split => (mixed[at], mixed[at + 1]) = (dry[at], given.back[at]),
                Monitor::Null => {
                    for c in 0..CHANNELS {
                        mixed[at + c] = (dry[at + c] + given.back[at + c]).clamp(LOWEST, HIGHEST);
                    }
                }
            }
        }
        let mut out = [0; BYTES];
        for (o, s) in out.as_chunks_mut::<4>().0.iter_mut().zip(mixed) {
            *o = (s << 8).to_le_bytes();
        }
        out
    }

    /// Writes one packet's time to `out`, whole, waiting as long as `out` makes it.
    pub fn write(self, out: &mut impl Write, given: &Given) -> io::Result<()> {
        out.write_all(&self.mix(given))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::PAYLOAD;

    fn words(bytes: &[u8]) -> Vec<i32> {
        bytes.as_chunks::<4>().0.iter().map(|b| i32::from_le_bytes(*b)).collect()
    }

    fn given(left: [u8; 3], right: [u8; 3], back: [i32; 2]) -> Given {
        let mut dry = [0; PAYLOAD];
        dry[..3].copy_from_slice(&left);
        dry[3..6].copy_from_slice(&right);
        let mut b = [0; SAMPLES];
        b[..2].copy_from_slice(&back);
        Given { index: 0, dry, back: b, came: true }
    }

    #[test]
    fn split_is_dry_left_and_return_left() {
        let out = words(&Monitor::Split.mix(&given([0, 0, 5], [0, 0, 9], [-5, -9])));
        assert_eq!(out[..4], [5 << 8, -5 << 8, 0, 0]);
    }

    #[test]
    fn null_adds_them_and_shows_the_one_step_where_inversion_saturated() {
        let out = words(&Monitor::Null.mix(&given([0, 0, 5], [0x80, 0, 0], [-5, HIGHEST])));
        assert_eq!(out[..2], [0, -1 << 8]);
        // With no return it is the dry.
        let out = words(&Monitor::Null.mix(&given([0, 0, 5], [0xff, 0xff, 0xf7], [0, 0])));
        assert_eq!(out[..2], [5 << 8, -9 << 8]);
        // Held at the end it would pass.
        let out = words(&Monitor::Null.mix(&given([0x7f, 0xff, 0xff], [0x80, 0, 0], [5, -5])));
        assert_eq!(out[..2], [HIGHEST << 8, LOWEST << 8]);
    }
}
