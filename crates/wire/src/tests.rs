//! No socket is opened here: packets and announcements are made by hand, with documentation
//! addresses (RFC 5737). Moved here from vkro's `takeup` (`tests.rs`), 2026-12-04.

use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

use crate::{Count, announcement, header, l24};

const SDP: &str = "v=0\r\no=- 1 0 IN IP4 192.0.2.10\r\ns=tracks-1-8\r\nc=IN IP4 239.69.10.1/1\r\n\
t=0 0\r\nm=audio 5004 RTP/AVP 127\r\na=rtpmap:127 L24/48000/8\r\na=ptime:1\r\n";

fn sap(flags: u8, auth_words: u8, payload_type: bool) -> Vec<u8> {
    let mut p = vec![0x20 | flags, auth_words, 0x12, 0x34, 192, 0, 2, 10];
    p.extend(std::iter::repeat_n(0, auth_words as usize * 4));
    if payload_type {
        p.extend(b"application/sdp\0");
    }
    p.extend(SDP.as_bytes());
    p
}

#[test]
fn an_announcement_is_read() {
    for pt in [false, true] {
        let a = announcement(&sap(0, 0, pt)).unwrap();
        assert_eq!(a.name, "tracks-1-8");
        assert_eq!(a.group, Some(Ipv4Addr::new(239, 69, 10, 1)));
        assert_eq!(a.port, Some(5004));
        assert_eq!(a.rtpmap.as_deref(), Some("L24/48000/8"));
        assert_eq!((a.encoding.as_deref(), a.rate, a.channels), (Some("L24"), Some(48000), Some(8)));
        assert_eq!(a.origin, Some(Ipv4Addr::new(192, 0, 2, 10)));
        assert!(!a.deleted);
        assert!(a.attributes.contains(&"ptime:1".to_string()));
    }
}

#[test]
fn an_announcement_with_authentication_or_ending_is_read() {
    assert_eq!(announcement(&sap(0, 2, true)).unwrap().name, "tracks-1-8");
    assert!(announcement(&sap(0x04, 0, true)).unwrap().deleted);
}

#[test]
fn what_is_not_an_announcement_is_not_read() {
    assert_eq!(announcement(&[]), None);
    assert_eq!(announcement(&sap(0x02, 0, true)), None); // encrypted
    let mut v2 = sap(0, 0, true);
    v2[0] = 0x40;
    assert_eq!(announcement(&v2), None);
}

/// An RTP packet of `frames` frames of `channels` channels, every sample `value`.
fn rtp(seq: u16, ssrc: u32, channels: usize, frames: usize, value: i32) -> Vec<u8> {
    let mut p = vec![0x80, 127];
    p.extend(seq.to_be_bytes());
    p.extend((seq as u32 * 48).to_be_bytes());
    p.extend(ssrc.to_be_bytes());
    for _ in 0..channels * frames {
        p.extend(&value.to_be_bytes()[1..]);
    }
    p
}

#[test]
fn a_header_is_read() {
    let h = header(&rtp(7, 99, 2, 48, 0)).unwrap();
    assert_eq!((h.payload_type, h.sequence, h.timestamp, h.ssrc, h.payload), (127, 7, 336, 99, 12));
    assert_eq!(header(&[0x40; 20]), None);
    assert_eq!(header(&[0x80; 8]), None);
    // With one CSRC and an extension of one word.
    let mut p = vec![0x91, 127, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 5, 0xbe, 0xde, 0, 1, 1, 2, 3, 4];
    p.extend([0; 6]);
    assert_eq!(header(&p).unwrap().payload, 24);
}

#[test]
fn packets_are_counted_and_gaps_found() {
    let mut c = Count::default();
    let t = Instant::now();
    for (i, seq) in [65534u16, 65535, 0, 3, 2, 4].into_iter().enumerate() {
        c.packet(&rtp(seq, 1, 8, 48, 0), 8, t + Duration::from_millis(i as u64));
    }
    // 1 and 2 were skipped over at 3; 2 then came late.
    assert_eq!((c.packets, c.lost, c.late, c.malformed, c.frames), (6, 2, 1, 0, 48));
    assert_eq!(c.longest, Duration::from_millis(1));
    // A new sender starts afresh.
    c.packet(&rtp(1000, 2, 8, 48, 0), 8, t + Duration::from_millis(9));
    assert_eq!((c.lost, c.late), (2, 1));
    assert_eq!(c.longest, Duration::from_millis(4));
}

#[test]
fn peaks_are_read_from_24_bit_samples() {
    let mut c = Count::default();
    c.packet(&rtp(0, 1, 2, 48, -4_194_304), 2, Instant::now()); // -0.5
    assert_eq!(c.take_peaks(), vec![0.5, 0.5]);
    assert_eq!(c.take_peaks(), vec![0.0, 0.0]);
    // A payload that isn't whole frames.
    let mut p = rtp(1, 1, 2, 48, 0);
    p.push(0);
    c.packet(&p, 2, Instant::now());
    assert_eq!(c.malformed, 1);
}

#[test]
fn a_24_bit_sample_is_read_with_its_sign() {
    assert_eq!(l24([0x00, 0x00, 0x00]), 0.0);
    assert_eq!(l24([0x80, 0x00, 0x00]), -1.0);
    assert_eq!(l24([0x40, 0x00, 0x00]), 0.5);
    assert_eq!(l24([0xff, 0xff, 0xff]), -1.0 / 8_388_608.0);
}

mod placing {
    use crate::{Clock, Lane, Out, Stream, window};
    use std::net::Ipv4Addr;

    const WINDOW: u64 = 4800;

    /// Two 8-channel streams and a stereo one, on groups nothing uses.
    pub fn streams() -> Vec<Stream> {
        [("one", 8), ("two", 8), ("pair", 2)]
            .iter()
            .enumerate()
            .map(|(i, &(name, channels))| Stream {
                name: name.into(),
                group: Ipv4Addr::new(239, 1, 2, i as u8 + 1),
                port: 6000,
                channels,
                rate: 48000,
                origin: Ipv4Addr::new(192, 0, 2, 9),
            })
            .collect()
    }

    /// A packet of `frames` frames from timestamp `ts`, each sample telling its frame and channel.
    fn pkt(ts: u32, ssrc: u32, channels: usize, frames: u32) -> Vec<u8> {
        let mut p = vec![0x80, 127, 0, 0];
        p.extend(ts.to_be_bytes());
        p.extend(ssrc.to_be_bytes());
        for f in 0..frames {
            for c in 0..channels {
                p.extend(&value(ts.wrapping_add(f), c).to_be_bytes()[1..]);
            }
        }
        p
    }

    /// The sample at timestamp `ts` on channel `c`: within 24 bits, signed, every one different.
    fn value(ts: u32, c: usize) -> i32 {
        ((ts % 100_000) as i32 * 16 + c as i32) - 800_000
    }

    fn as_f32(v: i32) -> f32 {
        v as f32 / 8_388_608.0
    }

    fn pair() -> Lane {
        assert_eq!(window(48000), WINDOW);
        Lane::new(streams()[2].clone(), vec![0, 1])
    }

    /// The audio and silences given out, as (frames of audio, frames of silence) in order, and
    /// every sample of the audio.
    fn take(outs: &[Out]) -> (Vec<(u64, u64)>, Vec<f32>) {
        let mut shape = Vec::new();
        let mut samples = Vec::new();
        for o in outs {
            match o {
                Out::Audio(f) => {
                    shape.push((f.len() as u64 / 2, 0));
                    samples.extend(f);
                }
                Out::Silence { frames, .. } => shape.push((0, *frames)),
            }
        }
        (shape, samples)
    }

    #[test]
    fn packets_in_order_come_out_exactly() {
        let (mut lane, mut clock) = (pair(), Clock::default());
        for ts in [0, 48, 96] {
            lane.accept(&pkt(ts, 7, 2, 48), &mut clock).unwrap();
        }
        lane.begin(lane.first.unwrap());
        let (shape, samples) = take(&lane.drain(false));
        assert_eq!(shape, vec![(48, 0), (48, 0), (48, 0)]);
        let want: Vec<f32> = (0..144).flat_map(|t| [as_f32(value(t, 0)), as_f32(value(t, 1))]).collect();
        assert_eq!(samples, want);
        assert_eq!((lane.gaps, lane.late, lane.packets), (0, 0, 3));
    }

    #[test]
    fn a_packet_reordered_within_the_window_takes_its_place() {
        let (mut lane, mut clock) = (pair(), Clock::default());
        lane.accept(&pkt(0, 7, 2, 48), &mut clock).unwrap();
        lane.begin(lane.first.unwrap());
        lane.accept(&pkt(96, 7, 2, 48), &mut clock).unwrap();
        let mut outs = lane.drain(false);
        lane.accept(&pkt(48, 7, 2, 48), &mut clock).unwrap();
        outs.extend(lane.drain(false));
        let (shape, samples) = take(&outs);
        assert_eq!(shape, vec![(48, 0), (48, 0), (48, 0)]);
        assert_eq!(samples[96 * 2], as_f32(value(96, 0)));
        assert_eq!(lane.gaps, 0);
    }

    #[test]
    fn a_lost_packet_is_silence_once_the_window_has_passed_and_a_late_one_is_counted() {
        let (mut lane, mut clock) = (pair(), Clock::default());
        lane.accept(&pkt(0, 7, 2, 48), &mut clock).unwrap();
        lane.begin(lane.first.unwrap());
        lane.accept(&pkt(96, 7, 2, 48), &mut clock).unwrap();
        assert_eq!(take(&lane.drain(false)).0, vec![(48, 0)]);
        // Not given up for lost until the newest is a window past it.
        let mut ts = 144;
        while (ts as u64) < 48 + WINDOW {
            lane.accept(&pkt(ts, 7, 2, 48), &mut clock).unwrap();
            assert!(take(&lane.drain(false)).0.is_empty());
            ts += 48;
        }
        lane.accept(&pkt(ts, 7, 2, 48), &mut clock).unwrap();
        let outs = lane.drain(false);
        assert_eq!(outs[0], Out::Silence { at: 48, frames: 48 });
        assert_eq!((lane.gaps, lane.missing), (1, 48));
        lane.accept(&pkt(48, 7, 2, 48), &mut clock).unwrap();
        assert_eq!(lane.late, 1);
    }

    #[test]
    fn the_timestamp_wraps_without_a_gap() {
        let (mut lane, mut clock) = (pair(), Clock::default());
        let start = u32::MAX - 47;
        for ts in [start, start.wrapping_add(48), start.wrapping_add(96)] {
            lane.accept(&pkt(ts, 7, 2, 48), &mut clock).unwrap();
        }
        lane.begin(lane.first.unwrap());
        let (shape, samples) = take(&lane.drain(false));
        assert_eq!(shape, vec![(48, 0), (48, 0), (48, 0)]);
        assert_eq!(samples[48 * 2], as_f32(value(0, 0)));
    }

    #[test]
    fn two_streams_start_together_by_their_timestamps() {
        let mut clock = Clock::default();
        let (mut a, mut b) = (pair(), Lane::new(streams()[0].clone(), vec![7]));
        a.accept(&pkt(1000, 1, 2, 48), &mut clock).unwrap();
        b.accept(&pkt(1030, 2, 8, 48), &mut clock).unwrap();
        a.accept(&pkt(1048, 1, 2, 48), &mut clock).unwrap();
        let start = a.first.unwrap().max(b.first.unwrap());
        a.begin(start);
        b.begin(start);
        // a's first packet is cut to start where b's does: timestamp 1030.
        let (_, samples) = take(&a.drain(false));
        assert_eq!(samples[0], as_f32(value(1030, 0)));
        assert_eq!(samples.len(), (18 + 48) * 2);
        let b_out = b.drain(false);
        let Out::Audio(f) = &b_out[0] else { panic!() };
        assert_eq!(f[0], as_f32(value(1030, 7)));
    }

    #[test]
    fn a_new_sender_or_a_jump_ends_the_take() {
        let (mut lane, mut clock) = (pair(), Clock::default());
        lane.accept(&pkt(0, 7, 2, 48), &mut clock).unwrap();
        assert!(lane.accept(&pkt(48, 8, 2, 48), &mut clock).is_err());
        let (mut lane, mut clock) = (pair(), Clock::default());
        lane.accept(&pkt(0, 7, 2, 48), &mut clock).unwrap();
        assert!(lane.accept(&pkt(48_000 * 3600, 7, 2, 48), &mut clock).is_err());
    }

    #[test]
    fn a_clock_begun_at_a_known_timestamp_places_a_stream_whose_first_packet_is_lost() {
        let mut clock = Clock::begun_at(u32::MAX - 47);
        let mut lane = pair();
        lane.begin(clock.origin().unwrap());
        // The packet at the known timestamp never comes; the next two are across the wrap.
        lane.accept(&pkt(0, 7, 2, 48), &mut clock).unwrap();
        lane.accept(&pkt(48, 7, 2, 48), &mut clock).unwrap();
        let (shape, samples) = take(&lane.drain_to(clock.origin().unwrap() + 144));
        assert_eq!(shape, vec![(0, 48), (48, 0), (48, 0)]);
        assert_eq!(samples[0], as_f32(value(0, 0)));
        assert_eq!(Clock::default().origin(), None);
    }

    #[test]
    fn frames_are_given_out_up_to_a_place_without_waiting() {
        let mut clock = Clock::begun_at(0);
        let (mut lane, origin) = (pair(), clock.origin().unwrap());
        lane.begin(origin);
        lane.accept(&pkt(0, 7, 2, 48), &mut clock).unwrap();
        lane.accept(&pkt(96, 7, 2, 48), &mut clock).unwrap();
        // Part of a packet: the rest of it is kept.
        let (shape, samples) = take(&lane.drain_to(origin + 20));
        assert_eq!((shape, samples.len()), (vec![(20, 0)], 40));
        let (shape, samples) = take(&lane.drain_to(origin + 60));
        assert_eq!(shape, vec![(28, 0), (0, 12)]);
        assert_eq!(samples[0], as_f32(value(20, 0)));
        // The rest of the same gap, and what came after it; nothing twice.
        assert_eq!(take(&lane.drain_to(origin + 144)).0, vec![(0, 36), (48, 0)]);
        assert!(lane.drain_to(origin + 100).is_empty());
        assert_eq!((lane.gaps, lane.missing, lane.late), (1, 48, 0));
        // Too late: its place has been given out.
        lane.accept(&pkt(48, 7, 2, 48), &mut clock).unwrap();
        assert_eq!(lane.late, 1);
        // Nothing at all there.
        assert_eq!(lane.drain_to(origin + 192), vec![Out::Silence { at: 144, frames: 48 }]);
        assert_eq!(lane.gaps, 2);
    }

    #[test]
    fn a_new_sender_is_taken_when_expected_and_what_waited_is_kept() {
        let mut clock = Clock::begun_at(0);
        let (mut lane, origin) = (pair(), clock.origin().unwrap());
        lane.begin(origin);
        lane.accept(&pkt(0, 7, 2, 48), &mut clock).unwrap();
        lane.new_sender();
        // Its places go on, even an hour later.
        let hour = 48_000 * 3600;
        lane.accept(&pkt(hour, 8, 2, 48), &mut clock).unwrap();
        let (shape, samples) = take(&lane.drain_to(origin + 96));
        assert_eq!(shape, vec![(48, 0), (0, 48)]);
        assert_eq!(samples[0], as_f32(value(0, 0)));
        assert_eq!(lane.reach(), u64::from(hour) + 48);
        // Only the one: the next new sender, unannounced, ends it again.
        assert!(lane.accept(&pkt(hour + 48, 9, 2, 48), &mut clock).is_err());
    }

    #[test]
    fn what_is_still_missing_at_the_end_is_silence() {
        let (mut lane, mut clock) = (pair(), Clock::default());
        lane.accept(&pkt(0, 7, 2, 48), &mut clock).unwrap();
        lane.begin(lane.first.unwrap());
        lane.accept(&pkt(144, 7, 2, 48), &mut clock).unwrap();
        let (shape, _) = take(&lane.drain(true));
        assert_eq!(shape, vec![(48, 0), (0, 96), (48, 0)]);
    }
}

#[test]
fn a_lane_reaches_as_far_as_its_newest_packet() {
    use crate::{Clock, Lane};
    let mut lane = Lane::new(placing::streams()[2].clone(), vec![0]);
    let mut clock = Clock::default();
    let pkt = |ts: u32| {
        let mut p = vec![0x80, 127, 0, 0];
        p.extend(ts.to_be_bytes());
        p.extend(7u32.to_be_bytes());
        p.extend([0u8; 48 * 6]);
        p
    };
    lane.accept(&pkt(0), &mut clock).unwrap();
    lane.begin(lane.first.unwrap());
    lane.accept(&pkt(480), &mut clock).unwrap();
    assert_eq!(lane.reach(), 528);
}
