//! The box and the sender over `127.0.0.1`.

mod common;

use std::time::Duration;

use a67_return::audio::{FRAMES, PACKET, PAYLOAD, Process};
use a67_return::run::samples;
use a67_return::send::{Ended, Pace, Plan};
use a67_return::source::Source;
use common::{Box_, run};

/// A run unpaced, its timestamps wrapping early in it.
fn plan(at: std::net::SocketAddrV4, packets: u32) -> Plan {
    let mut plan = Plan::new(at);
    plan.pace = Pace::Unpaced;
    plan.long = Some(PACKET * packets);
    plan.first = u32::MAX - 100 * FRAMES as u32 + 1;
    plan
}

#[test]
fn noise_comes_back_each_frame_the_inverse_of_what_was_sent_at_its_place() {
    let the_box = Box_::start(Process::Invert);
    let (outcome, heard) = run(&plan(the_box.at, 3000), Source::noise(11, 0));
    let c = &outcome.counts;
    assert_eq!(outcome.ended, Ended::Complete);
    assert_eq!((c.sent, c.given, c.returned, c.lost()), (3000, 3000, 3000, 0));
    assert_eq!((c.late, c.reordered, c.duplicated, c.wrong, c.stray, c.stale), (0, 0, 0, 0, 0, 0));
    // The same noise again, to hold each place against.
    let mut again = Source::noise(11, 0);
    let mut sent = [0; PAYLOAD];
    assert_eq!(heard.len(), 3000);
    for (k, g) in heard.iter().enumerate() {
        again.next(&mut sent).unwrap();
        assert_eq!((g.index, g.came), (k as u64, true));
        assert_eq!(g.dry, sent, "packet {k}");
        assert_eq!(g.back, samples(&sent).map(|s| -s), "packet {k}");
    }
}

#[test]
fn thru_comes_back_as_it_went_and_is_wrong_if_inversion_was_expected() {
    let the_box = Box_::start(Process::Thru);
    let mut p = plan(the_box.at, 100);
    p.expect = Process::Thru;
    let (outcome, heard) = run(&p, Source::noise(2, 0));
    assert_eq!((outcome.counts.returned, outcome.counts.wrong), (100, 0));
    assert!(heard.iter().all(|g| g.back == samples(&g.dry)));

    p.expect = Process::Invert;
    let (outcome, _) = run(&p, Source::noise(2, 0));
    assert_eq!((outcome.counts.wrong, outcome.counts.unprocessed), (100, 100));
    assert_eq!(outcome.counts.first_wrong, Some(0));
}

#[test]
fn the_one_value_with_no_opposite_saturates_and_is_expected_to() {
    let path = std::env::temp_dir().join(format!("a67-return-lowest-{}.s24", std::process::id()));
    // 48 frames and one more: the lowest value on the left, the highest on the right.
    std::fs::write(&path, [0, 0, 0x80, 0xff, 0xff, 0x7f].repeat(FRAMES + 1)).unwrap();
    let the_box = Box_::start(Process::Invert);
    let mut p = plan(the_box.at, 0);
    p.long = None;
    let (outcome, heard) = run(&p, Source::file(&path).unwrap());
    std::fs::remove_file(&path).unwrap();
    assert_eq!((outcome.counts.sent, outcome.counts.returned, outcome.counts.wrong), (2, 2, 0));
    assert_eq!(heard[0].back[..2], [8_388_607, -8_388_607]);
    // The last packet is filled out with silence.
    assert_eq!(heard[1].back[..4], [8_388_607, -8_388_607, 0, 0]);
}

#[test]
fn a_run_paced_by_the_clock_has_its_returns_in_time() {
    let the_box = Box_::start(Process::Invert);
    let mut p = Plan::new(the_box.at);
    p.long = Some(Duration::from_millis(300));
    p.lead = Duration::from_millis(500);
    let began = std::time::Instant::now();
    let (outcome, heard) = run(&p, Source::noise(1, 0));
    // The last packet's time came the lead after it went.
    assert!(began.elapsed() >= Duration::from_millis(799));
    assert_eq!((outcome.counts.sent, outcome.counts.lost(), outcome.counts.late), (300, 0, 0));
    assert_eq!(outcome.counts.wrong, 0);
    assert!(heard.iter().all(|g| g.came && g.back == samples(&g.dry).map(|s| -s)));
}
