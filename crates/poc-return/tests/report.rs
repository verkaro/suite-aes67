//! A run's report, and the files it's kept in.

mod common;

use std::io::Write;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use a67_return::audio::{PACKET, Process};
use a67_return::report::{About, new_file, render};
use a67_return::send::Plan;
use a67_return::source::Source;
use common::relay::{Fault, Relay};
use common::{Box_, run, scratch};

fn said(plan: &Plan) -> String {
    let (outcome, _) = run(plan, Source::noise(1, 0));
    render(&About { plan, source: "noise".into(), began: "today".into() }, &outcome)
}

fn plan(at: std::net::SocketAddrV4) -> Plan {
    let mut plan = Plan::new(at);
    plan.long = Some(PACKET * 400);
    plan.lead = Duration::from_millis(250);
    plan
}

#[test]
fn a_clean_run_passes_and_says_what_it_saw() {
    let the_box = Box_::start(Process::Invert);
    let mut p = plan(the_box.at);
    p.window = 100;
    let text = said(&p);
    for want in [
        "frames sent:       19200 (400 packets)",
        "frames returned:   19200 (400 packets)",
        "every returned frame exactly the inverse of what was sent: yes",
        "packets lost:       0",
        "packets late:       0",
        "packets reordered:  0",
        "packets duplicated: 0",
        "whole run                  400",
        "first 0.1 s",
        "last 0.1 s",
        "least lead with nothing late: ",
        "PASS: every frame sent came back",
    ] {
        assert!(text.contains(want), "{want:?} not in:\n{text}");
    }
}

#[test]
fn what_went_wrong_is_the_verdict() {
    let the_box = Box_::start(Process::Invert);
    let mut p = plan(the_box.at);
    let relay = Relay::start(the_box.at, p.first, |k| k != 3, |_| Fault::Pass);
    p.to = relay.at;
    let text = said(&p);
    assert!(text.contains("NOT A PASS: 1 packets never came back"), "{text}");
    assert!(text.contains("(of those that came back)"), "{text}");
    assert!(text.contains("shorter than 10 min"), "{text}");

    let late = Relay::start(
        the_box.at,
        p.first,
        |_| true,
        |k| match k {
            3 => Fault::Delay(Duration::from_millis(600)),
            _ => Fault::Pass,
        },
    );
    p.to = late.at;
    let text = said(&p);
    assert!(text.contains("LATE: every frame came back exactly, but 1 packets"), "{text}");
    // At least the delay would have been needed.
    let needed: f64 =
        text.split("This run needed ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
    assert!((600.0..5000.0).contains(&needed), "{needed}");

    p.to = the_box.at;
    p.expect = Process::Thru;
    let text = said(&p);
    assert!(text.contains("FAIL: 400 returns weren't what was expected, the first at frame 0."), "{text}");
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> =
        dir.read_dir().unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

#[test]
fn reports_are_new_files_numbered_on() {
    let dir = scratch("numbered");
    std::fs::write(dir.join("a67-return-007.txt"), "kept").unwrap();
    std::fs::write(dir.join("a67-return-notes.txt"), "not one").unwrap();
    let (a, mut file) = new_file(&dir).unwrap();
    file.write_all(b"new").unwrap();
    let (b, _) = new_file(&dir).unwrap();
    assert_eq!(
        (a.file_name().unwrap(), b.file_name().unwrap()),
        ("a67-return-008.txt".as_ref(), "a67-return-009.txt".as_ref())
    );
    assert_eq!(std::fs::read_to_string(dir.join("a67-return-007.txt")).unwrap(), "kept");
    assert_eq!(names(&dir).len(), 4);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_program_prints_its_report_and_keeps_it() {
    let the_box = Box_::start(Process::Invert);
    let dir = scratch("printed");
    let ran = Command::new(env!("CARGO_BIN_EXE_a67-return"))
        .args(["send", "--to", &the_box.at.to_string(), "--noise", "--for", "300ms", "--lead", "250ms"])
        .arg("--reports")
        .arg(&dir)
        .output()
        .unwrap();
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
    let printed = String::from_utf8(ran.stdout).unwrap();
    assert!(printed.contains("PASS:"), "{printed}");
    assert_eq!(names(&dir), ["a67-return-001.txt"]);
    assert_eq!(std::fs::read_to_string(dir.join("a67-return-001.txt")).unwrap(), printed);
    std::fs::remove_dir_all(dir).unwrap();
}
