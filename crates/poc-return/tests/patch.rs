//! Patching: two sources at a box with a control port, on `127.0.0.1`.

mod common;

use std::net::SocketAddrV4;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, ScopedJoinHandle};
use std::time::{Duration, Instant};

use a67_return::audio::SAMPLES;
use a67_return::echo::Announcing;
use a67_return::pairing::Heard;
use a67_return::patch::{ask, version};
use a67_return::run::{Given, samples};
use a67_return::send::{Ended, Outcome, Plan, send};
use a67_return::source::Source;
use common::{Box_, local, v4};

/// Who the tests say they are.
const ADA: &str = "ada@tablet";

fn plan(to: SocketAddrV4, name: &str) -> Plan {
    let mut plan = Plan::new(to);
    plan.lead = Duration::from_millis(200);
    plan.name = Some(name.into());
    plan.patched = true;
    plan
}

/// Looks until `ready`, and gives what was said.
fn look(control: SocketAddrV4, ready: impl Fn(&str) -> bool) -> String {
    let began = Instant::now();
    loop {
        let said = ask(control, ADA, None).unwrap();
        if ready(&said) {
            return said;
        }
        assert!(began.elapsed() < Duration::from_secs(4), "the box said:\n{said}");
        thread::sleep(Duration::from_millis(10));
    }
}

fn take(control: SocketAddrV4, name: &str) -> String {
    let now = version(&ask(control, ADA, None).unwrap()).unwrap();
    ask(control, ADA, Some((name, now))).unwrap()
}

type Ran = (Outcome, Vec<Given>);

fn running<'s, 'e>(
    scope: &'s thread::Scope<'s, 'e>,
    plan: &'e Plan,
    seed: u64,
    stop: &'e AtomicBool,
) -> ScopedJoinHandle<'s, Ran> {
    scope.spawn(move || {
        let mut heard = Vec::new();
        let outcome = send(plan, Source::noise(seed, 0), stop, &mut |g| {
            heard.push(g.clone());
            Ok(())
        })
        .unwrap();
        (outcome, heard)
    })
}

/// The stretches of packets that came back, as (first, how many).
fn stretches(heard: &[Given]) -> Vec<(u64, u64)> {
    let mut out: Vec<(u64, u64)> = Vec::new();
    for g in heard.iter().filter(|g| g.came) {
        match out.last_mut() {
            Some((from, n)) if *from + *n == g.index => *n += 1,
            _ => out.push((g.index, 1)),
        }
    }
    out
}

#[test]
fn the_box_switches_while_running_and_what_it_does_not_take_gets_nothing() {
    let the_box = Box_::patched(None);
    let control = the_box.control.unwrap();
    let (one, two) = (plan(the_box.at, "one"), plan(the_box.at, "two"));
    let stop = AtomicBool::new(false);
    let (a, b) = thread::scope(|scope| {
        let a = running(scope, &one, 1, &stop);
        let b = running(scope, &two, 2, &stop);
        look(control, |s| s.contains("\"one\"") && s.contains("\"two\""));
        let rest = || thread::sleep(Duration::from_millis(300));
        rest(); // nothing taken
        for name in ["one", "two", "one"] {
            let said = take(control, name);
            assert!(said.contains(&format!("takes \"{name}\"")), "{said}");
            rest();
        }
        stop.store(true, Ordering::SeqCst);
        (a.join().unwrap(), b.join().unwrap())
    });
    for (outcome, heard) in [&a, &b] {
        // Taken away and taken back, and neither run ended for it.
        assert_eq!(outcome.ended, Ended::Stopped);
        assert_eq!((outcome.counts.wrong, outcome.counts.late, outcome.counts.stray), (0, 0, 0));
        for g in heard {
            let want = if g.came { samples(&g.dry).map(|s| -s) } else { [0; SAMPLES] };
            assert_eq!(g.back, want, "packet {}", g.index);
        }
    }
    let (ones, twos) = (stretches(&a.1), stretches(&b.1));
    assert_eq!((ones.len(), twos.len()), (2, 1), "{ones:?} {twos:?}");
    // Nothing before the first take; then about 300 ms of each.
    assert!(ones[0].0 > 200, "{ones:?}");
    assert!([ones[0].1, twos[0].1, ones[1].1].iter().all(|n| (200..2000).contains(n)), "{ones:?} {twos:?}");
    // The first source had nothing while the second was taken.
    assert!(ones[1].0 - (ones[0].0 + ones[0].1) > 200, "{ones:?}");
    // A new SSRC at each change.
    let ssrcs: Vec<u32> = a.0.takes.iter().chain(&b.0.takes).map(|t| t.ssrc).collect();
    assert_eq!(ssrcs.len(), 3);
    assert!(ssrcs[0] != ssrcs[1] && ssrcs[0] != ssrcs[2] && ssrcs[1] != ssrcs[2], "{ssrcs:?}");
}

#[test]
fn a_stale_change_is_refused_and_nothing_changes() {
    let the_box = Box_::patched(None);
    let control = the_box.control.unwrap();
    let (one, two) = (plan(the_box.at, "one"), plan(the_box.at, "two"));
    let stop = AtomicBool::new(false);
    let a = thread::scope(|scope| {
        let a = running(scope, &one, 1, &stop);
        let b = running(scope, &two, 2, &stop);
        let began = version(&look(control, |s| s.contains("\"one\"") && s.contains("\"two\""))).unwrap();
        ask(control, ADA, Some(("one", began))).unwrap();
        thread::sleep(Duration::from_millis(100));
        // Another, who began before that.
        let refused = ask(control, "bo@desk", Some(("two", began))).unwrap_err();
        assert!(refused.starts_with("the patch changed since you began, by ada@tablet at "), "{refused}");
        assert!(refused.contains(": look at it again, then take"), "{refused}");
        assert!(refused.contains(&format!("nothing changed: version {}, the box takes \"one\"", began + 1)));
        thread::sleep(Duration::from_millis(200));
        let said = ask(control, ADA, None).unwrap();
        assert_eq!(version(&said), Some(began + 1));
        // The command line says the same, and fails.
        let command = |args: &[&str]| {
            Command::new(env!("CARGO_BIN_EXE_a67-return"))
                .args(["patch", "--control", &control.to_string()])
                .args(args)
                .output()
                .unwrap()
        };
        let looked = command(&[]);
        assert!(looked.status.success());
        assert!(String::from_utf8_lossy(&looked.stdout).contains("takes \"one\""));
        let stale = command(&["--take", "two", "--since", &began.to_string()]);
        assert!(!stale.status.success());
        assert!(String::from_utf8_lossy(&stale.stderr).contains("changed since you began"));
        stop.store(true, Ordering::SeqCst);
        b.join().unwrap();
        a.join().unwrap()
    });
    // Taken once, and to the end.
    assert_eq!(stretches(&a.1).len(), 1);
    assert_eq!(a.0.takes.len(), 1);
}

#[test]
fn the_return_announced_is_that_of_the_source_taken() {
    let listener = local();
    listener.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
    let announce = Announcing { name: "the room".into(), to: v4(&listener) };
    let the_box = Box_::patched(Some(announce));
    let control = the_box.control.unwrap();
    let (mut one, mut two) = (plan(the_box.at, "one"), plan(the_box.at, "two"));
    (one.announce, two.announce) = (Some(v4(&listener)), Some(v4(&listener)));
    let stop = AtomicBool::new(false);
    let mut heard = Heard::default();
    // Hears announcements until the list is as wanted.
    let mut until = |wanted: &dyn Fn(&str) -> bool| {
        let (began, mut buf) = (Instant::now(), [0u8; 2048]);
        loop {
            let list = heard.list();
            if wanted(&list) {
                return;
            }
            assert!(began.elapsed() < Duration::from_secs(4), "the list:\n{list}");
            if let Ok(n) = listener.recv(&mut buf) {
                heard.take(&buf[..n]);
            }
        }
    };
    // Whether the source called `name` is listed with a return, and only one return is listed.
    let alone = |list: &str, name: &str| {
        list.matches("its return").count() == 1
            && list
                .split("source ")
                .any(|s| s.starts_with(&format!("\"{name}\"")) && s.contains("its return"))
    };
    thread::scope(|scope| {
        let a = running(scope, &one, 1, &stop);
        let b = running(scope, &two, 2, &stop);
        look(control, |s| s.contains("\"one\"") && s.contains("\"two\""));
        until(&|l| l.matches("no return announced").count() == 2);
        take(control, "one");
        until(&|l| alone(l, "one"));
        take(control, "two");
        until(&|l| alone(l, "two"));
        stop.store(true, Ordering::SeqCst);
        (a.join().unwrap(), b.join().unwrap())
    });
}

#[test]
fn a_run_not_told_the_box_is_patched_takes_a_second_take_for_a_restart() {
    let the_box = Box_::patched(None);
    let control = the_box.control.unwrap();
    let (mut one, two) = (plan(the_box.at, "one"), plan(the_box.at, "two"));
    one.patched = false;
    let stop = AtomicBool::new(false);
    let a = thread::scope(|scope| {
        let a = running(scope, &one, 1, &stop);
        let b = running(scope, &two, 2, &stop);
        look(control, |s| s.contains("\"one\"") && s.contains("\"two\""));
        for name in ["one", "two", "one"] {
            take(control, name);
            thread::sleep(Duration::from_millis(150));
        }
        let a = a.join().unwrap();
        stop.store(true, Ordering::SeqCst);
        b.join().unwrap();
        a
    });
    assert!(matches!(a.0.ended, Ended::Restarted(_)), "{:?}", a.0.ended);
}
