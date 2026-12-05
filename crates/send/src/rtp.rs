//! RTP (RFC 3550) as sent: 24-bit samples (`L24`, big-endian) behind a header of twelve bytes,
//! with no CSRCs, extension, padding or marker.

/// The highest 24-bit sample.
pub const HIGHEST: i32 = 8_388_607;
/// The lowest. It has no opposite: inverted, it can only be [`HIGHEST`].
pub const LOWEST: i32 = -8_388_608;

/// One sample of 24-bit audio as sent (`L24`, big-endian). One beyond 24 bits is held at the
/// end it passed.
pub fn l24(sample: i32) -> [u8; 3] {
    let [_, a, b, c] = sample.clamp(LOWEST, HIGHEST).to_be_bytes();
    [a, b, c]
}

/// One sender's packets: its payload type, its SSRC and its own count of them.
#[derive(Debug, Clone)]
pub struct Packer {
    payload_type: u8,
    ssrc: u32,
    sequence: u16,
}

impl Packer {
    /// A sender whose first packet has the number `sequence`.
    pub fn new(payload_type: u8, ssrc: u32, sequence: u16) -> Packer {
        Packer { payload_type: payload_type & 0x7f, ssrc, sequence }
    }

    pub fn ssrc(&self) -> u32 {
        self.ssrc
    }

    /// Makes the next packet into `packet`, which is emptied first: `samples`, whole frames
    /// interleaved, the first of them at `timestamp`. Allocates only if `packet` must grow.
    pub fn packet(&mut self, timestamp: u32, samples: &[i32], packet: &mut Vec<u8>) {
        self.header(timestamp, packet);
        for &s in samples {
            packet.extend_from_slice(&l24(s));
        }
    }

    /// The same, from samples already encoded.
    pub fn packet_l24(&mut self, timestamp: u32, payload: &[u8], packet: &mut Vec<u8>) {
        self.header(timestamp, packet);
        packet.extend_from_slice(payload);
    }

    fn header(&mut self, timestamp: u32, packet: &mut Vec<u8>) {
        packet.clear();
        packet.extend_from_slice(&[0x80, self.payload_type]);
        packet.extend_from_slice(&self.sequence.to_be_bytes());
        packet.extend_from_slice(&timestamp.to_be_bytes());
        packet.extend_from_slice(&self.ssrc.to_be_bytes());
        self.sequence = self.sequence.wrapping_add(1);
    }
}
