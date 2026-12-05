//! The one format of the proof, and what B does to it.

use std::time::Duration;

use a67_send::l24;

pub const RATE: u32 = 48_000;
pub const CHANNELS: usize = 2;
/// Frames in a packet.
pub const FRAMES: usize = 48;
/// Samples in a packet.
pub const SAMPLES: usize = FRAMES * CHANNELS;
/// Bytes of audio in a packet.
pub const PAYLOAD: usize = SAMPLES * 3;
/// The time a packet's frames last.
pub const PACKET: Duration = Duration::from_millis(1);
pub const PAYLOAD_TYPE: u8 = 96;

/// One packet's audio as sent.
pub type Payload = [u8; PAYLOAD];

/// One sample as sent, as a 24-bit integer. `a67-wire` decodes it, and an `f32` holds all of it.
pub fn sample(s: [u8; 3]) -> i32 {
    (a67_wire::l24(s) * 8_388_608.0) as i32
}

/// What B does to the audio. Neither keeps anything between samples.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Process {
    /// Polarity inversion, so that dry and return added together are silence. The one value with
    /// no opposite saturates.
    #[default]
    Invert,
    Thru,
}

impl Process {
    pub fn named(name: &str) -> Option<Process> {
        match name {
            "invert" => Some(Process::Invert),
            "thru" => Some(Process::Thru),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Process::Invert => "invert",
            Process::Thru => "thru",
        }
    }

    /// Processes whole samples in place.
    pub fn apply(self, audio: &mut [u8]) {
        if self == Process::Invert {
            for s in audio.as_chunks_mut::<3>().0 {
                *s = l24(-sample(*s));
            }
        }
    }
}
