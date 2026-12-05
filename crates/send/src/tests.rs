//! No socket is opened here: what is made is read back by `a67-wire`.

use std::net::Ipv4Addr;

use a67_wire::{Clock, Lane, Out, Stream, header};

use crate::{HIGHEST, LOWEST, Packer, Session, l24};

#[test]
fn every_24_bit_sample_comes_back() {
    for v in LOWEST..=HIGHEST {
        assert_eq!(a67_wire::l24(l24(v)), v as f32 / 8_388_608.0, "{v}");
    }
}

#[test]
fn a_sample_beyond_24_bits_is_held_at_the_end_it_passed() {
    assert_eq!(l24(HIGHEST + 1), l24(HIGHEST));
    assert_eq!(l24(LOWEST - 1), l24(LOWEST));
    assert_eq!(l24(i32::MAX), [0x7f, 0xff, 0xff]);
    assert_eq!(l24(i32::MIN), [0x80, 0x00, 0x00]);
}

#[test]
fn packets_are_read_back_across_a_timestamp_wrap() {
    let stream = Stream {
        name: "pair".into(),
        group: Ipv4Addr::new(192, 0, 2, 2),
        port: 5104,
        channels: 2,
        rate: 48000,
        origin: Ipv4Addr::new(192, 0, 2, 1),
    };
    let (mut lane, mut clock) = (Lane::new(stream, vec![0, 1]), Clock::default());
    let mut packer = Packer::new(96, 0xdead_beef, u16::MAX);
    let first = u32::MAX - 95;
    let sample = |frame: i32, channel: i32| (frame * 2 + channel) * 1001 - 150_000;
    let mut packet = Vec::new();
    for k in 0..4u32 {
        let samples: Vec<i32> =
            (0..48).flat_map(|f| [sample((k * 48) as i32 + f, 0), sample((k * 48) as i32 + f, 1)]).collect();
        let timestamp = first.wrapping_add(k * 48);
        packer.packet(timestamp, &samples, &mut packet);
        let h = header(&packet).unwrap();
        assert_eq!(
            (h.payload_type, h.sequence, h.timestamp, h.ssrc, h.payload),
            (96, u16::MAX.wrapping_add(k as u16), timestamp, 0xdead_beef, 12)
        );
        assert_eq!(packet.len(), 12 + 48 * 2 * 3);
        lane.accept(&packet, &mut clock).unwrap();
    }
    lane.begin(lane.first.unwrap());
    let got: Vec<f32> = lane
        .drain(false)
        .into_iter()
        .flat_map(|o| match o {
            Out::Audio(f) => f,
            Out::Silence { .. } => panic!("a gap"),
        })
        .collect();
    let want: Vec<f32> =
        (0..192).flat_map(|f| [sample(f, 0), sample(f, 1)]).map(|v| v as f32 / 8_388_608.0).collect();
    assert_eq!(got, want);
    assert_eq!((lane.gaps, lane.late, lane.malformed), (0, 0, 0));
}

#[test]
fn encoded_samples_are_carried_as_they_are() {
    let mut a = Packer::new(96, 1, 7);
    let mut b = a.clone();
    let (mut one, mut two) = (Vec::new(), Vec::new());
    a.packet(48, &[1, -1], &mut one);
    b.packet_l24(48, &[0, 0, 1, 0xff, 0xff, 0xff], &mut two);
    assert_eq!(one, two);
}

fn session() -> Session {
    Session {
        name: "a pair".into(),
        origin: Ipv4Addr::new(192, 0, 2, 1),
        to: "192.0.2.2:5104".parse().unwrap(),
        payload_type: 96,
        rate: 48000,
        channels: 2,
        id: 7,
        version: 1,
        attributes: vec!["ptime:1".into()],
    }
}

#[test]
fn an_announcement_is_read_back() {
    for (packet, deleted) in [(session().announcement(), false), (session().deletion(), true)] {
        let packet = packet.unwrap();
        let a = a67_wire::announcement(&packet).unwrap();
        assert_eq!((a.name.as_str(), a.deleted), ("a pair", deleted));
        assert_eq!(a.origin, Some(Ipv4Addr::new(192, 0, 2, 1)));
        assert_eq!((a.group, a.port), (Some(Ipv4Addr::new(192, 0, 2, 2)), Some(5104)));
        assert_eq!((a.encoding.as_deref(), a.rate, a.channels), (Some("L24"), Some(48000), Some(2)));
        assert_eq!(a.attributes, ["rtpmap:96 L24/48000/2", "ptime:1"]);
        // Not to be taken for audio.
        assert_eq!(header(&packet), None);
    }
    let mut changed = session();
    changed.version = 2;
    assert_ne!(changed.announcement().unwrap()[2..4], session().announcement().unwrap()[2..4]);
}

#[test]
fn what_would_break_a_description_is_refused() {
    for name in ["", "two\r\nlines", &"x".repeat(201)] {
        let mut s = session();
        s.name = name.into();
        assert!(s.announcement().is_err(), "{name:?}");
    }
    let mut s = session();
    s.attributes = vec!["one\nm=audio 1 RTP/AVP 0".into()];
    assert!(s.announcement().is_err());
}
