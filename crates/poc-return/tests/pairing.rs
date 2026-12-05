//! A's source and B's return, announced to a listener on `127.0.0.1`.

mod common;

use std::net::UdpSocket;
use std::thread;
use std::time::{Duration, Instant};

use a67_return::audio::{PACKET, Process};
use a67_return::echo::Announcing;
use a67_return::pairing::{Heard, source_of};
use a67_return::send::Plan;
use a67_return::source::Source;
use a67_wire::announcement;
use common::{Box_, local, run, v4};

/// Takes announcements into `heard` until it says `enough`; every packet is kept in `all`.
fn until(listener: &UdpSocket, heard: &mut Heard, all: &mut Vec<Vec<u8>>, enough: impl Fn(&Heard) -> bool) {
    listener.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
    let (mut buf, began) = ([0u8; 2048], Instant::now());
    while !enough(heard) {
        assert!(began.elapsed() < Duration::from_secs(4), "heard only:\n{}", heard.list());
        if let Ok(n) = listener.recv(&mut buf) {
            heard.take(&buf[..n]);
            all.push(buf[..n].to_vec());
        }
    }
}

#[test]
fn which_return_is_whose_is_announced_while_it_runs_and_ended_with_it() {
    let listener = local();
    let announce = Announcing { name: "the room".into(), to: v4(&listener) };
    let the_box = Box_::announcing(local(), Process::Invert, Some(announce));
    let mut plan = Plan::new(the_box.at);
    plan.long = Some(PACKET * 1500);
    plan.name = Some("drums".into());
    plan.announce = Some(v4(&listener));
    let (mut heard, mut all) = (Heard::default(), Vec::new());
    thread::scope(|scope| {
        let running = scope.spawn(|| run(&plan, Source::noise(1, 0)).0);
        until(&listener, &mut heard, &mut all, |h| h.list().contains("its return"));
        let list = heard.list();
        let want = format!(
            "source \"drums\" from 127.0.0.1 to {}, L24/48000/2\n  its return \"the room\" from 127.0.0.1 to ",
            the_box.at
        );
        assert!(list.starts_with(&want), "{list}");
        // Both are ended with the run.
        until(&listener, &mut heard, &mut all, Heard::is_empty);
        let outcome = running.join().unwrap();
        // The announcements are no part of the audio.
        assert_eq!((outcome.counts.returned, outcome.counts.stray, outcome.counts.wrong), (1500, 0, 0));
    });
    // Said again each second, and the return's line names the source.
    let read: Vec<_> = all.iter().map(|p| announcement(p).unwrap()).collect();
    assert!(read.iter().filter(|a| a.name == "drums" && !a.deleted).count() >= 2);
    let back = read.iter().find(|a| a.name == "the room").unwrap();
    assert_eq!(source_of(back), Some(("127.0.0.1".parse().unwrap(), "drums")));
    assert!(back.attributes.contains(&"a67-return-of:127.0.0.1 drums".to_string()));
}

#[test]
fn a_source_with_no_name_has_no_return_announced() {
    let listener = local();
    let announce = Announcing { name: "the room".into(), to: v4(&listener) };
    let mut the_box = Box_::announcing(local(), Process::Invert, Some(announce));
    let mut plan = Plan::new(the_box.at);
    plan.long = Some(PACKET * 100);
    run(&plan, Source::noise(1, 0));
    the_box.stop();
    listener.set_nonblocking(true).unwrap();
    assert!(listener.recv(&mut [0; 2048]).is_err());
}
