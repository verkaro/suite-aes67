//! RTP (RFC 3550) as received: a packet's header, its 24-bit samples, and what is counted of a
//! stream: packets, losses by sequence number, the longest wait and each channel's peak. No
//! sockets here.
//!
//! Moved here from vkro's `takeup` (`probe.rs`), 2026-12-04.

use std::time::{Duration, Instant};

/// One sample of 24-bit audio as sent (`L24`, big-endian), as -1 to just under 1.
pub fn l24(s: [u8; 3]) -> f32 {
    (i32::from_be_bytes([s[0], s[1], s[2], 0]) >> 8) as f32 / 8_388_608.0
}

/// An RTP packet's header, as much as is counted here, and where its payload starts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Header {
    pub payload_type: u8,
    pub sequence: u16,
    pub timestamp: u32,
    pub ssrc: u32,
    pub payload: usize,
}

/// Reads an RTP header (RFC 3550). `None` if the packet isn't RTP version 2.
pub fn header(packet: &[u8]) -> Option<Header> {
    if packet.len() < 12 || packet[0] >> 6 != 2 {
        return None;
    }
    let csrcs = (packet[0] & 0x0f) as usize;
    let mut payload = 12 + 4 * csrcs;
    if packet[0] & 0x10 != 0 {
        let words = u16::from_be_bytes([*packet.get(payload + 2)?, *packet.get(payload + 3)?]) as usize;
        payload += 4 + 4 * words;
    }
    let mut end = packet.len();
    if packet[0] & 0x20 != 0 {
        end = end.checked_sub(*packet.last()? as usize)?; // padding
    }
    if payload > end {
        return None;
    }
    let u32_at = |i: usize| u32::from_be_bytes([packet[i], packet[i + 1], packet[i + 2], packet[i + 3]]);
    Some(Header {
        payload_type: packet[1] & 0x7f,
        sequence: u16::from_be_bytes([packet[2], packet[3]]),
        timestamp: u32_at(4),
        ssrc: u32_at(8),
        payload,
    })
}

/// What has been counted of one stream.
#[derive(Debug, Clone, Default)]
pub struct Count {
    pub packets: u64,
    /// Packets whose sequence number was skipped over: lost, or not yet arrived.
    pub lost: u64,
    /// Packets that came with a number already passed: late, or sent twice.
    pub late: u64,
    /// Packets not RTP, or whose payload isn't whole frames of 24-bit samples.
    pub malformed: u64,
    /// Frames in the last packet, from its payload's length.
    pub frames: usize,
    pub payload_type: Option<u8>,
    pub ssrc: Option<u32>,
    /// The longest time between two packets.
    pub longest: Duration,
    /// The loudest sample of each channel since the peaks were last taken, 0 to 1.
    pub peaks: Vec<f32>,
    pub last: Option<Instant>,
    next: Option<u16>,
}

impl Count {
    /// Counts one packet of a stream of `channels` channels of 24-bit samples, arrived `at`.
    pub fn packet(&mut self, packet: &[u8], channels: usize, at: Instant) {
        let Some(h) = header(packet) else {
            self.malformed += 1;
            return;
        };
        if let Some(last) = self.last {
            self.longest = self.longest.max(at.duration_since(last));
        }
        self.last = Some(at);
        self.packets += 1;
        self.payload_type = Some(h.payload_type);
        if self.ssrc.is_some_and(|s| s != h.ssrc) {
            // A new sender, as after its software restarted: its numbers start afresh.
            self.next = None;
        }
        self.ssrc = Some(h.ssrc);
        match self.next {
            None => self.next = Some(h.sequence.wrapping_add(1)),
            Some(want) => {
                let ahead = h.sequence.wrapping_sub(want);
                if ahead < 0x8000 {
                    self.lost += ahead as u64;
                    self.next = Some(h.sequence.wrapping_add(1));
                } else {
                    self.late += 1;
                }
            }
        }
        let audio = &packet[h.payload..];
        let frame = channels * 3;
        if frame == 0 || !audio.len().is_multiple_of(frame) {
            self.malformed += 1;
            return;
        }
        self.frames = audio.len() / frame;
        if self.peaks.len() != channels {
            self.peaks = vec![0.0; channels];
        }
        for f in audio.chunks_exact(frame) {
            for (c, s) in f.as_chunks::<3>().0.iter().enumerate() {
                self.peaks[c] = self.peaks[c].max(l24(*s).abs());
            }
        }
    }

    /// The peaks since they were last taken, set back to nothing.
    pub fn take_peaks(&mut self) -> Vec<f32> {
        let n = self.peaks.len();
        std::mem::replace(&mut self.peaks, vec![0.0; n])
    }
}
