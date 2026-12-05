//! A's account of a run, with no socket or clock in it: each packet sent, each return, and the
//! return's frames given out in their places when their time comes. The times are the caller's.
//!
//! A packet's time comes when A plays its dry copy: [`Run::give`]. A return that isn't there by
//! then is silence in its place, and late if it comes after all, lost if it never does.

use std::time::{Duration, Instant};

use a67_wire::{Clock, Lane, Out, Stream, header};

use crate::audio::{CHANNELS, FRAMES, PAYLOAD, Payload, Process, RATE, SAMPLES, sample};
use crate::stats::{Spread, Trips};

/// Packets remembered: half a minute and more of them. A return older than that can't be compared.
pub const RING: usize = 1 << 15;
/// The longest lead, well within what is remembered.
pub const LONGEST_LEAD: Duration = Duration::from_secs(10);
/// Packets in the first and last five minutes of a run.
pub const WINDOW: u64 = 5 * 60 * 1000;

/// A packet in `recent` whose return hasn't come; one that came late has [`LATE`] set.
const AWAY: u32 = u32::MAX;
const LATE: u32 = 1 << 31;

/// One end of a long run.
#[derive(Debug, Clone, PartialEq)]
pub struct End {
    pub spread: Option<Spread>,
    pub lost: u64,
    pub late: u64,
}

/// One sender's stretch of returns, in a patched run: B has a new SSRC at each change.
#[derive(Debug, Clone, PartialEq)]
pub struct Take {
    pub ssrc: u32,
    /// The first and the last packet it returned.
    pub from: u64,
    pub to: u64,
    /// How many it returned.
    pub back: u64,
}

impl Take {
    /// Packets between its first and its last that it didn't return.
    pub fn missing(&self) -> u64 {
        (self.to - self.from + 1).saturating_sub(self.back)
    }
}

/// The most takes remembered: far more than anyone patches in a run.
const TAKES: usize = 10_000;

/// What is measured of a run, besides its counts.
#[derive(Debug, Clone, PartialEq)]
pub struct Figures {
    pub whole: Option<Spread>,
    /// The first and the last window of packets, if the run is long enough that they're apart.
    pub ends: Option<[End; 2]>,
    /// The least time any return had before its time, in nanoseconds: negative if it came after.
    pub least_spare: Option<i64>,
}

fn nanos_from(from: Instant, to: Instant) -> i64 {
    match to.checked_duration_since(from) {
        Some(d) => d.as_nanos() as i64,
        None => -(from.duration_since(to).as_nanos() as i64),
    }
}

#[derive(Clone)]
struct Slot {
    sent: Instant,
    /// When its time came.
    due: Option<Instant>,
    /// When its return first came.
    back: Option<Instant>,
    dry: Payload,
}

/// One packet's time come: what A sent, and what is back for the same frames.
#[derive(Debug, Clone)]
pub struct Given {
    /// Which packet, from 0.
    pub index: u64,
    pub dry: Payload,
    /// The return, frames interleaved; silence where nothing had come.
    pub back: [i32; SAMPLES],
    /// Whether the return was there in time.
    pub came: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Counts {
    pub sent: u64,
    /// Packets whose time has come.
    pub given: u64,
    /// Packets that came back, each counted once, in time or not.
    pub returned: u64,
    /// Of those whose time has come, the ones that came back.
    returned_given: u64,
    /// Came back after their time.
    pub late: u64,
    /// Came back after a later one had.
    pub reordered: u64,
    /// Copies of a return already in.
    pub duplicated: u64,
    /// Returns whose audio wasn't what was expected.
    pub wrong: u64,
    /// Of those, the ones that were just what was sent, unprocessed.
    pub unprocessed: u64,
    /// The first frame, from the run's start, that came back wrong.
    pub first_wrong: Option<u64>,
    /// Packets that weren't a return of anything sent.
    pub stray: u64,
    /// Returns too old to compare.
    pub stale: u64,
}

impl Counts {
    /// Packets whose time has come and whose return never has.
    pub fn lost(&self) -> u64 {
        self.given - self.returned_given
    }
}

pub struct Run {
    expect: Process,
    first: u32,
    ring: Vec<Slot>,
    lane: Lane,
    clock: Clock,
    highest: Option<u64>,
    counts: Counts,
    trips: Trips,
    first_trips: Trips,
    first_late: u64,
    /// Each recent packet's round trip in microseconds, for the last window.
    recent: Vec<u32>,
    window: u64,
    least_spare: Option<i64>,
    /// Whether B is patched: a new SSRC is then a new take, not B started again.
    patched: bool,
    takes: Vec<Take>,
    /// The sender last taken into the lane, in a patched run. A straggler can make it an
    /// earlier one for a moment.
    sender: Option<u32>,
}

impl Run {
    /// A run whose first packet has the timestamp `first`, expecting back what `expect` makes of
    /// what it sends, from `stream`.
    pub fn new(stream: Stream, first: u32, expect: Process, window: u64) -> Run {
        let mut lane = Lane::new(stream, (0..CHANNELS).collect());
        let clock = Clock::begun_at(first);
        lane.begin(clock.origin().expect("begun"));
        Run {
            expect,
            first,
            ring: Vec::new(),
            lane,
            clock,
            highest: None,
            counts: Counts::default(),
            trips: Trips::default(),
            first_trips: Trips::default(),
            first_late: 0,
            // Room for the window, and for what is sent and not yet due.
            recent: vec![AWAY; window as usize + RING],
            window,
            least_spare: None,
            patched: false,
            takes: Vec::new(),
            sender: None,
        }
    }

    /// Expects B to be patched.
    pub fn patched(mut self) -> Run {
        self.patched = true;
        self
    }

    /// The stretches of returns, one a sender, in a patched run.
    pub fn takes(&self) -> &[Take] {
        &self.takes
    }

    /// Notes packet `index` returned by the sender `ssrc`.
    fn take(&mut self, ssrc: u32, index: u64) {
        if let Some(t) = self.takes.iter_mut().rev().find(|t| t.ssrc == ssrc) {
            (t.from, t.to) = (t.from.min(index), t.to.max(index));
            t.back += 1;
        } else if self.takes.len() < TAKES {
            self.takes.push(Take { ssrc, from: index, to: index, back: 1 });
        }
    }

    pub fn counts(&self) -> &Counts {
        &self.counts
    }

    /// The timestamp of packet `index`.
    pub fn timestamp(&self, index: u64) -> u32 {
        self.first.wrapping_add((index as u32).wrapping_mul(FRAMES as u32))
    }

    /// The next packet, sent `at`.
    pub fn sent(&mut self, dry: &Payload, at: Instant) {
        let slot = Slot { sent: at, due: None, back: None, dry: *dry };
        let i = self.counts.sent as usize % RING;
        if i == self.ring.len() {
            self.ring.push(slot);
        } else {
            self.ring[i] = slot;
        }
        let n = self.recent.len() as u64;
        self.recent[(self.counts.sent % n) as usize] = AWAY;
        self.counts.sent += 1;
    }

    fn spare(&mut self, nanos: i64) {
        self.least_spare = Some(self.least_spare.map_or(nanos, |least| least.min(nanos)));
    }

    /// The round trips and the time to spare, as seen so far.
    pub fn figures(&self) -> Figures {
        let (given, window) = (self.counts.given, self.window);
        let ends = (window > 0 && given >= 2 * window).then(|| {
            let first = End {
                spread: self.first_trips.spread(),
                lost: window - self.first_trips.spread().map_or(0, |s| s.count),
                late: self.first_late,
            };
            let (mut trips, mut lost, mut late) = (Trips::default(), 0, 0);
            for index in given - window..given {
                match self.recent[(index % self.recent.len() as u64) as usize] {
                    AWAY => lost += 1,
                    trip => {
                        late += u64::from(trip & LATE != 0);
                        trips.add(u64::from(trip & !LATE));
                    }
                }
            }
            [first, End { spread: trips.spread(), lost, late }]
        });
        Figures { whole: self.trips.spread(), ends, least_spare: self.least_spare }
    }

    /// When the oldest packet whose time hasn't come was sent.
    pub fn waiting_since(&self) -> Option<Instant> {
        (self.counts.given < self.counts.sent).then(|| self.ring[self.counts.given as usize % RING].sent)
    }

    /// Whether the oldest packet whose time hasn't come is back.
    pub fn next_is_back(&self) -> bool {
        self.counts.given < self.counts.sent && self.ring[self.counts.given as usize % RING].back.is_some()
    }

    /// The time of the oldest packet still waiting has come, at `due`.
    pub fn give(&mut self, due: Instant) -> Option<Given> {
        let index = self.counts.given;
        if index >= self.counts.sent {
            return None;
        }
        let slot = &mut self.ring[index as usize % RING];
        slot.due = Some(due);
        let dry = slot.dry;
        let came = slot.back.is_some();
        if let Some(back) = slot.back {
            self.spare(nanos_from(back, due));
        }
        self.counts.returned_given += u64::from(came);
        let end = self.clock.origin().expect("begun") + (index + 1) * FRAMES as u64;
        let mut back = [0; SAMPLES];
        let mut at = 0;
        for out in self.lane.drain_to(end) {
            match out {
                Out::Audio(frames) => {
                    for (b, f) in back[at..].iter_mut().zip(&frames) {
                        *b = (f * 8_388_608.0) as i32;
                    }
                    at += frames.len();
                }
                Out::Silence { frames, .. } => at += frames as usize * CHANNELS,
            }
        }
        self.counts.given += 1;
        Some(Given { index, dry, back, came })
    }

    /// Which packet a return's timestamp is that of.
    fn index(&self, timestamp: u32) -> Option<u64> {
        let newest = self.counts.sent.checked_sub(1)?;
        let from_newest = timestamp.wrapping_sub(self.timestamp(newest)) as i32 as i64;
        if from_newest > 0 || from_newest % FRAMES as i64 != 0 {
            return None;
        }
        newest.checked_add_signed(from_newest / FRAMES as i64)
    }

    /// A packet that came `at`. An error when B has started again, which ends the run.
    pub fn arrived(&mut self, packet: &[u8], at: Instant) -> Result<(), String> {
        let found = header(packet).and_then(|h| Some((h, self.index(h.timestamp)?)));
        let Some((h, index)) = found else {
            self.counts.stray += 1;
            return Ok(());
        };
        if self.counts.sent - index > RING as u64 {
            self.counts.stale += 1;
            return Ok(());
        }
        let slot = &self.ring[index as usize % RING];
        let (dry, first) = (slot.dry, slot.back.is_none());
        let audio = &packet[h.payload..];
        let mut want = dry;
        self.expect.apply(&mut want);
        if first && audio.len() == PAYLOAD {
            if self.patched && self.sender.replace(h.ssrc).is_some_and(|s| s != h.ssrc) {
                self.lane.new_sender();
            }
            self.lane.accept(packet, &mut self.clock)?;
            if self.patched {
                self.take(h.ssrc, index);
            }
        }
        if audio != want {
            self.counts.wrong += 1;
            self.counts.unprocessed += u64::from(audio == dry);
            let differs = audio
                .chunks(CHANNELS * 3)
                .zip(want.chunks(CHANNELS * 3))
                .position(|(a, w)| a != w)
                .unwrap_or(0);
            let frame = index * FRAMES as u64 + differs as u64;
            self.counts.first_wrong = Some(self.counts.first_wrong.map_or(frame, |f| f.min(frame)));
        }
        if audio.len() != PAYLOAD {
            return Ok(()); // not a packet of this run's shape: its place stays empty
        }
        if !first {
            self.counts.duplicated += 1;
            return Ok(());
        }
        let slot = &mut self.ring[index as usize % RING];
        slot.back = Some(at);
        let (sent, due) = (slot.sent, slot.due);
        self.counts.returned += 1;
        let us = at.saturating_duration_since(sent).as_micros().min(u128::from(LATE - 2)) as u32;
        self.trips.add(us.into());
        if let Some(due) = due {
            self.counts.late += 1;
            self.counts.returned_given += 1;
            self.spare(nanos_from(at, due));
        }
        if index < self.window {
            self.first_trips.add(us.into());
            self.first_late += u64::from(due.is_some());
        }
        let n = self.recent.len() as u64;
        self.recent[(index % n) as usize] = us | if due.is_some() { LATE } else { 0 };
        match self.highest {
            Some(highest) if index < highest => self.counts.reordered += 1,
            _ => self.highest = Some(index),
        }
        Ok(())
    }
}

/// A return's samples, as the integers sent.
pub fn samples(payload: &Payload) -> [i32; SAMPLES] {
    let s = payload.as_chunks::<3>().0;
    std::array::from_fn(|i| sample(s[i]))
}

/// The stream a run's returns are: B's, at `from`, to A.
pub fn returns(from: std::net::SocketAddrV4) -> Stream {
    Stream {
        name: "the box".into(),
        group: *from.ip(),
        port: from.port(),
        channels: CHANNELS,
        rate: RATE,
        origin: *from.ip(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::PAYLOAD_TYPE;
    use a67_send::Packer;

    fn dry(k: u64) -> Payload {
        std::array::from_fn(|i| (k as usize * 7 + i) as u8)
    }

    fn run(first: u32) -> Run {
        Run::new(returns("192.0.2.2:5104".parse().unwrap()), first, Process::Invert, 4)
    }

    /// B's return of packet `k`.
    fn back(run: &Run, k: u64, b: &mut Packer) -> Vec<u8> {
        let mut audio = dry(k);
        Process::Invert.apply(&mut audio);
        let mut p = Vec::new();
        b.packet_l24(run.timestamp(k), &audio, &mut p);
        p
    }

    #[test]
    fn a_return_is_late_only_once_its_time_has_passed() {
        let (mut run, mut b, t) = (run(u32::MAX - 10), Packer::new(PAYLOAD_TYPE, 9, 0), Instant::now());
        for k in 0..3 {
            run.sent(&dry(k), t);
        }
        run.arrived(&back(&run, 0, &mut b), t).unwrap();
        assert!(run.next_is_back());
        assert!(run.give(t).unwrap().came);
        let g = run.give(t).unwrap();
        assert_eq!((g.came, g.back), (false, [0; SAMPLES]));
        assert_eq!((run.counts().lost(), run.counts().late), (1, 0));
        run.arrived(&back(&run, 1, &mut b), t).unwrap();
        run.arrived(&back(&run, 1, &mut b), t).unwrap();
        let c = run.counts();
        assert_eq!((c.lost(), c.late, c.duplicated, c.reordered, c.wrong), (0, 1, 1, 0, 0));
        // Packet 2's time hasn't come: nothing is yet lost of it.
        assert_eq!((c.sent, c.given), (3, 2));
        assert!(run.give(t).is_some());
        assert!(run.give(t).is_none());
    }

    #[test]
    fn what_is_no_return_of_this_run_is_set_aside() {
        let (mut run, mut b, t) = (run(0), Packer::new(PAYLOAD_TYPE, 9, 0), Instant::now());
        run.arrived(&back(&run, 0, &mut b), t).unwrap(); // nothing sent yet
        run.sent(&dry(0), t);
        run.arrived(&back(&run, 1, &mut b), t).unwrap(); // not yet sent
        let mut between = back(&run, 0, &mut b);
        between[7] = 5; // a timestamp within a packet
        run.arrived(&between, t).unwrap();
        run.arrived(b"not RTP", t).unwrap();
        assert_eq!((run.counts().stray, run.counts().returned), (4, 0));
        // Short: wrong, and its place stays empty.
        let mut short = back(&run, 0, &mut b);
        short.truncate(short.len() - 6);
        run.arrived(&short, t).unwrap();
        assert_eq!((run.counts().wrong, run.counts().returned), (1, 0));
    }

    #[test]
    fn a_new_sender_ends_it() {
        let (mut run, t) = (run(0), Instant::now());
        run.sent(&dry(0), t);
        run.sent(&dry(1), t);
        run.arrived(&back(&run, 0, &mut Packer::new(PAYLOAD_TYPE, 9, 0)), t).unwrap();
        let again = back(&run, 1, &mut Packer::new(PAYLOAD_TYPE, 10, 0));
        assert!(run.arrived(&again, t).unwrap_err().contains("started again"));
    }

    #[test]
    fn a_long_run_keeps_finding_places_and_calls_the_very_old_stale() {
        let (mut run, mut b, t) = (run(5), Packer::new(PAYLOAD_TYPE, 9, 0), Instant::now());
        let packets = RING as u64 * 2 + 10;
        for k in 0..packets {
            run.sent(&dry(k), t);
            if k != 3 {
                run.arrived(&back(&run, k, &mut b), t).unwrap();
            }
            assert_eq!(run.give(t).unwrap().came, k != 3);
        }
        run.arrived(&back(&run, 3, &mut b), t).unwrap();
        let c = run.counts();
        assert_eq!((c.returned, c.stale, c.late, c.lost(), c.wrong), (packets - 1, 1, 0, 1, 0));
    }

    #[test]
    fn round_trips_and_time_to_spare_are_measured_and_a_long_run_told_at_both_ends() {
        let (mut run, mut b, t) = (run(0), Packer::new(PAYLOAD_TYPE, 9, 0), Instant::now());
        let ms = Duration::from_millis;
        // Twelve packets at a lead of 10 ms, in windows of four. Packet 1 is lost; 2 takes
        // 12 ms; 9 is lost; 11 takes 7 ms; the rest 2 ms.
        for k in 0..12 {
            let sent = t + ms(k);
            run.sent(&dry(k), sent);
            let trip = match k {
                1 | 9 => None,
                2 => Some(12),
                11 => Some(7),
                _ => Some(2),
            };
            if let Some(trip) = trip.filter(|&t| t <= 10) {
                run.arrived(&back(&run, k, &mut b), sent + ms(trip)).unwrap();
            }
            run.give(sent + ms(10)).unwrap();
            if let Some(trip) = trip.filter(|&t| t > 10) {
                run.arrived(&back(&run, k, &mut b), sent + ms(trip)).unwrap();
            }
        }
        let f = run.figures();
        let whole = f.whole.unwrap();
        assert_eq!((whole.count, whole.least, whole.greatest), (10, ms(2), ms(12)));
        // 2 came 2 ms after its time: so 12 ms of lead would have had nothing late.
        assert_eq!(f.least_spare, Some(-2_000_000));
        let [first, last] = f.ends.unwrap();
        assert_eq!((first.lost, first.late, first.spread.unwrap().greatest), (1, 1, ms(12)));
        assert_eq!((last.lost, last.late, last.spread.unwrap().greatest), (1, 0, ms(7)));
    }

    #[test]
    fn a_short_run_is_not_told_at_its_ends() {
        let (mut run, t) = (run(0), Instant::now());
        for k in 0..7 {
            run.sent(&dry(k), t);
            run.give(t);
        }
        assert_eq!((run.figures().ends, run.figures().whole, run.figures().least_spare), (None, None, None));
    }

    #[test]
    fn a_patched_run_takes_a_new_sender_for_a_new_take_and_keeps_what_waited() {
        let (mut run, t) = (run(u32::MAX - 100).patched(), Instant::now());
        let (mut one, mut two) = (Packer::new(PAYLOAD_TYPE, 9, 0), Packer::new(PAYLOAD_TYPE, 10, 0));
        for k in 0..8 {
            run.sent(&dry(k), t);
        }
        // Not taken; then taken, packet 2 lost; then a change before 1 and 3 were due.
        run.arrived(&back(&run, 1, &mut one), t).unwrap();
        run.arrived(&back(&run, 3, &mut one), t).unwrap();
        run.arrived(&back(&run, 6, &mut two), t).unwrap();
        // A straggler of the first, and the second goes on.
        run.arrived(&back(&run, 4, &mut one), t).unwrap();
        run.arrived(&back(&run, 7, &mut two), t).unwrap();
        let came: Vec<bool> = (0..8)
            .map(|k| {
                let g = run.give(t).unwrap();
                let mut want = dry(k);
                Process::Invert.apply(&mut want);
                assert_eq!(g.back, if g.came { samples(&want) } else { [0; SAMPLES] }, "packet {k}");
                g.came
            })
            .collect();
        assert_eq!(came, [false, true, false, true, true, false, true, true]);
        assert_eq!(
            run.takes(),
            [Take { ssrc: 9, from: 1, to: 4, back: 3 }, Take { ssrc: 10, from: 6, to: 7, back: 2 }]
        );
        assert_eq!((run.takes()[0].missing(), run.counts().lost(), run.counts().wrong), (1, 3, 0));
    }
}
