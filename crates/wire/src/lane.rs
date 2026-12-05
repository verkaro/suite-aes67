//! One stream's packets put in the place their RTP timestamps say, and its frames given out in
//! order: what was sent, sample for sample, with nothing resampled. A packet that never came is
//! silence in its place, its place and length said. Streams whose senders share a timestamp base
//! stay aligned through one [`Clock`]; with no shared base their places can't be compared.
//! No sockets or files here.
//!
//! Moved here from vkro's `takeup` (`netrec.rs`), 2026-12-04.

use std::collections::BTreeMap;

use crate::net::Stream;
use crate::rtp::{header, l24};

/// How far past a missing packet the newest may run before the packet is given up for lost: a
/// tenth of a second at the stream's rate.
pub fn window(rate: u32) -> u64 {
    rate as u64 / 10
}

/// A timestamp further than this from the last is a sender started again, not a packet: ten
/// minutes at the stream's rate.
fn jump(rate: u32) -> u64 {
    600 * rate as u64
}

/// What a lane gives to be written: frames of its picked channels, interleaved, or silence.
#[derive(Debug, Clone, PartialEq)]
pub enum Out {
    Audio(Vec<f32>),
    /// Frames missing, and where they start, in frames from the take's start.
    Silence {
        at: u64,
        frames: u64,
    },
}

/// Where timestamps are counted from: the first one seen of any stream, so the streams' places
/// can be compared. A shared base is the senders'; this only unwraps it.
#[derive(Debug, Default)]
pub struct Clock(Option<(u32, u64)>);

/// The first timestamp's place: far from 0 either way, so that unwrapping never goes below it.
const ORIGIN: u64 = 1 << 40;

impl Clock {
    /// A clock begun at a timestamp already known, as by whoever chose it: places are counted
    /// from there, whichever packet comes first, even if that one never does.
    pub fn begun_at(timestamp: u32) -> Clock {
        Clock(Some((timestamp, ORIGIN)))
    }

    /// The place of the first timestamp, once there is one.
    pub fn origin(&self) -> Option<u64> {
        self.0.map(|(_, place)| place)
    }
}

/// One stream: its packets put in order by timestamp, and the frames given out in order.
#[derive(Debug)]
pub struct Lane {
    pub stream: Stream,
    /// The stream's channels to keep, from 0, in the order of the tracks they become.
    pub picks: Vec<usize>,
    pending: BTreeMap<u64, Vec<f32>>,
    /// The place of the next frame to give out, once the take has started.
    next: Option<u64>,
    start: u64,
    /// The end of the newest packet.
    newest: u64,
    last: Option<(u32, u64)>,
    ssrc: Option<u32>,
    pub first: Option<u64>,
    pub packets: u64,
    pub gaps: u64,
    pub missing: u64,
    /// Packets that came after their place had been given out (as silence).
    pub late: u64,
    pub malformed: u64,
    /// Frames the caller has said it wrote ([`Lane::wrote`]).
    out: u64,
    /// Whether the last frames given out were silence, so that one gap isn't counted twice.
    silent: bool,
    /// Whether the next packet is expected from a new sender, after however long.
    renewed: bool,
}

impl Lane {
    pub fn new(stream: Stream, picks: Vec<usize>) -> Lane {
        Lane {
            stream,
            picks,
            pending: BTreeMap::new(),
            next: None,
            start: 0,
            newest: 0,
            last: None,
            ssrc: None,
            first: None,
            packets: 0,
            gaps: 0,
            missing: 0,
            late: 0,
            malformed: 0,
            out: 0,
            silent: false,
            renewed: false,
        }
    }

    /// Takes a packet in. An error when the sender has started again (a new SSRC, or a timestamp
    /// that jumped), since what follows has no place in this take.
    pub fn accept(&mut self, packet: &[u8], clock: &mut Clock) -> Result<(), String> {
        let Some(h) = header(packet) else {
            self.malformed += 1;
            return Ok(());
        };
        let channels = self.stream.channels;
        let audio = &packet[h.payload..];
        if audio.is_empty() || !audio.len().is_multiple_of(channels * 3) {
            self.malformed += 1;
            return Ok(());
        }
        if self.ssrc.is_some_and(|s| s != h.ssrc) {
            return Err(format!("{}'s sender started again (a new SSRC)", self.stream.name));
        }
        self.ssrc = Some(h.ssrc);
        let renewed = std::mem::take(&mut self.renewed);
        let at = match (self.last, clock.0) {
            (Some((t, e)), _) | (None, Some((t, e))) => {
                e.wrapping_add_signed(h.timestamp.wrapping_sub(t) as i32 as i64)
            }
            (None, None) => {
                clock.0 = Some((h.timestamp, ORIGIN));
                ORIGIN
            }
        };
        if self.last.is_some() && !renewed && at.abs_diff(self.newest) > jump(self.stream.rate) {
            return Err(format!("{}'s timestamps jumped: its sender started again", self.stream.name));
        }
        self.last = Some((h.timestamp, at));
        self.packets += 1;
        self.first.get_or_insert(at);
        let n = (audio.len() / (channels * 3)) as u64;
        self.newest = self.newest.max(at + n);
        if self.next.is_some_and(|next| at + n <= next) {
            self.late += 1;
            return Ok(());
        }
        let mut frames = Vec::with_capacity(n as usize * self.picks.len());
        for f in audio.chunks_exact(channels * 3) {
            for &c in &self.picks {
                let s = &f[c * 3..c * 3 + 3];
                frames.push(l24([s[0], s[1], s[2]]));
            }
        }
        self.pending.insert(at, frames);
        Ok(())
    }

    /// Lets the next packet's sender be a new one: its SSRC is taken for the stream's, and
    /// however long it has been, that isn't taken for a restart. Places, and what is waiting to
    /// be given out, are kept. For a receiver that has reason to expect it; the timestamps must
    /// still be on the same base, and within half their circle of the last.
    pub fn new_sender(&mut self) {
        self.ssrc = None;
        self.renewed = true;
    }

    /// How far its newest packet reaches past the take's start, in frames.
    pub fn reach(&self) -> u64 {
        self.newest.saturating_sub(self.start)
    }

    /// Starts giving out frames from `start`: what came before is let go.
    pub fn begin(&mut self, start: u64) {
        self.start = start;
        self.next = Some(start);
    }

    /// The frames that can be given out now: in order, with silence for a packet given up for
    /// lost once the newest is a `window` past it, or for every one still missing when `all`.
    pub fn drain(&mut self, all: bool) -> Vec<Out> {
        let mut out = Vec::new();
        let Some(mut next) = self.next else { return out };
        let p = self.picks.len();
        while let Some((&at, _)) = self.pending.first_key_value() {
            let mut frames = self.pending.remove(&at).unwrap();
            let n = (frames.len() / p) as u64;
            if at + n <= next {
                continue; // before the start, or a copy of what was given out
            }
            if at < next {
                frames.drain(..((next - at) as usize * p)); // overlaps the start
            } else if at > next {
                if !all && self.newest - next <= window(self.stream.rate) {
                    self.pending.insert(at, frames); // may yet come
                    break;
                }
                self.gaps += 1;
                self.missing += at - next;
                out.push(Out::Silence { at: next - self.start, frames: at - next });
                next = at;
            }
            next += (frames.len() / p) as u64;
            self.silent = false;
            out.push(Out::Audio(frames));
        }
        self.next = Some(next);
        out
    }

    /// Every frame up to the place `end`, given out now, with silence for whatever hasn't come:
    /// for a player whose time for them has come, with no wait for a late packet. What lies past
    /// `end` is kept. A gap given out in pieces is counted once.
    pub fn drain_to(&mut self, end: u64) -> Vec<Out> {
        let mut out = Vec::new();
        let Some(mut next) = self.next else { return out };
        let p = self.picks.len();
        while next < end {
            match self.pending.first_key_value() {
                Some((&at, _)) if at <= next => {
                    let mut frames = self.pending.remove(&at).unwrap();
                    if at + (frames.len() / p) as u64 <= next {
                        continue; // before the start, or a copy of what was given out
                    }
                    frames.drain(..((next - at) as usize * p));
                    if next + (frames.len() / p) as u64 > end {
                        let kept = frames.split_off((end - next) as usize * p);
                        self.pending.entry(end).or_insert(kept);
                    }
                    next += (frames.len() / p) as u64;
                    self.silent = false;
                    out.push(Out::Audio(frames));
                }
                first => {
                    let to = first.map_or(end, |(&at, _)| at.min(end));
                    self.gaps += u64::from(!self.silent);
                    self.missing += to - next;
                    self.silent = true;
                    out.push(Out::Silence { at: next - self.start, frames: to - next });
                    next = to;
                }
            }
        }
        self.next = Some(next);
        out
    }

    /// Frames the caller has said it wrote: of what [`Lane::drain`] gave, as much as was kept.
    pub fn written_out(&self) -> u64 {
        self.out
    }

    /// Says `n` more frames were written.
    pub fn wrote(&mut self, n: u64) {
        self.out += n;
    }
}
