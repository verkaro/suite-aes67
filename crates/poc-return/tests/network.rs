//! What a network might do to a run, done by a relay on `127.0.0.1`, and a box that goes away.

mod common;

use std::sync::atomic::AtomicBool;
use std::thread;
use std::time::Duration;

use a67_return::audio::{FRAMES, Process, SAMPLES};
use a67_return::run::samples;
use a67_return::send::{Ended, Plan, send};
use a67_return::source::Source;
use common::relay::{Fault, Relay};
use common::{Box_, local, run, v4};

/// Paced by the clock, with a lead no jitter of a busy machine comes near; its timestamps wrap
/// early in it.
fn plan(at: std::net::SocketAddrV4, millis: u64) -> Plan {
    let mut plan = Plan::new(at);
    plan.long = Some(Duration::from_millis(millis));
    plan.lead = Duration::from_millis(250);
    plan.first = u32::MAX - 20 * FRAMES as u32 + 1;
    plan
}

#[test]
fn what_is_lost_and_what_is_late_are_silence_in_their_places_and_counted_apart() {
    // The first return of all among the lost.
    const LOST_BACK: [u64; 5] = [0, 5, 6, 7, 200];
    const LOST_OUT: u64 = 100;
    const LATE: [u64; 3] = [50, 51, 300];
    const TWICE: [u64; 2] = [10, 450];
    let the_box = Box_::start(Process::Invert);
    let mut p = plan(the_box.at, 600);
    let relay = Relay::start(
        the_box.at,
        p.first,
        |k| k != LOST_OUT,
        |k| match k {
            k if LOST_BACK.contains(&k) => Fault::Drop,
            // Four times the lead.
            k if LATE.contains(&k) => Fault::Delay(Duration::from_secs(1)),
            k if TWICE.contains(&k) => Fault::Twice,
            400 => Fault::Behind(403),
            500 => Fault::Behind(502),
            _ => Fault::Pass,
        },
    );
    p.to = relay.at;
    let (outcome, heard) = run(&p, Source::noise(5, 0));
    let c = &outcome.counts;
    assert_eq!(outcome.ended, Ended::Complete);
    assert_eq!((c.sent, c.given), (600, 600));
    assert_eq!((c.lost(), c.late), (6, 3));
    assert_eq!(c.returned, 600 - 6);
    // The two held back, and the three that came late.
    assert_eq!((c.reordered, c.duplicated), (5, 2));
    assert_eq!((c.wrong, c.stray, c.stale), (0, 0, 0));
    assert_eq!(heard.len(), 600);
    for (k, g) in heard.iter().enumerate() {
        let k = k as u64;
        assert_eq!(g.index, k);
        let missing = LOST_BACK.contains(&k) || k == LOST_OUT || LATE.contains(&k);
        assert_eq!(g.came, !missing, "packet {k}");
        let want = if missing { [0; SAMPLES] } else { samples(&g.dry).map(|s| -s) };
        assert_eq!(g.back, want, "packet {k}");
    }
}

#[test]
fn a_return_with_one_bit_turned_is_found_and_its_frame_said() {
    let the_box = Box_::start(Process::Invert);
    let mut p = plan(the_box.at, 100);
    let relay =
        Relay::start(the_box.at, p.first, |_| true, |k| if k == 30 { Fault::Spoil } else { Fault::Pass });
    p.to = relay.at;
    let (outcome, _) = run(&p, Source::noise(5, 0));
    let c = &outcome.counts;
    assert_eq!((c.returned, c.wrong, c.unprocessed), (100, 1, 0));
    assert_eq!(c.first_wrong, Some(31 * FRAMES as u64 - 1));
}

#[test]
fn a_box_started_again_ends_the_run_and_is_said() {
    let mut first = Box_::start(Process::Invert);
    let at = first.at;
    let mut p = plan(at, 10_000);
    p.lead = Duration::from_millis(50);
    let outcome = thread::scope(|scope| {
        let running = scope.spawn(|| run(&p, Source::noise(1, 0)).0);
        thread::sleep(Duration::from_millis(300));
        first.stop();
        drop(first);
        let socket = std::net::UdpSocket::bind(at).unwrap();
        let _second = Box_::on(socket, Process::Invert);
        running.join().unwrap()
    });
    let Ended::Restarted(why) = &outcome.ended else { panic!("{:?}", outcome.ended) };
    assert!(why.contains("started again"), "{why}");
    assert!(outcome.counts.returned > 100 && outcome.counts.sent < 10_000);
}

#[test]
fn with_no_box_there_everything_is_lost() {
    let nowhere = v4(&local()); // bound, and let go at once
    let mut p = plan(nowhere, 100);
    p.lead = Duration::from_millis(20);
    let outcome = send(&p, Source::noise(1, 0), &AtomicBool::new(false), &mut |_| {}).unwrap();
    assert_eq!(outcome.ended, Ended::Complete);
    assert_eq!((outcome.counts.sent, outcome.counts.returned, outcome.counts.lost()), (100, 0, 100));
}

#[test]
fn a_run_told_to_stop_sends_no_more() {
    let the_box = Box_::start(Process::Invert);
    let p = plan(the_box.at, 60_000);
    let stop = AtomicBool::new(false);
    let outcome = thread::scope(|scope| {
        scope.spawn(|| {
            thread::sleep(Duration::from_millis(200));
            stop.store(true, std::sync::atomic::Ordering::SeqCst);
        });
        send(&p, Source::noise(1, 0), &stop, &mut |_| {}).unwrap()
    });
    assert_eq!(outcome.ended, Ended::Stopped);
    assert!(outcome.counts.sent < 5000);
    assert_eq!((outcome.counts.given, outcome.counts.lost()), (outcome.counts.sent, 0));
}
