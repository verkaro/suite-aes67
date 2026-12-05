//! Monitoring: the program's audio read through a real pipe, as a player would take it.

mod common;

use std::io::Read;
use std::net::SocketAddrV4;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use a67_return::audio::{FRAMES, PAYLOAD, Process, SAMPLES};
use a67_return::monitor::BYTES;
use a67_return::run::samples;
use a67_return::source::{QUIET, Source};
use common::relay::{Fault, Relay};
use common::{Box_, scratch};

fn sending(
    to: SocketAddrV4,
    monitor: &str,
    long: &str,
    lead: &str,
    name: &str,
) -> (Child, std::path::PathBuf) {
    let dir = scratch(name);
    let child = Command::new(env!("CARGO_BIN_EXE_a67-return"))
        .args(["send", "--to", &to.to_string(), "--noise", "--for", long, "--lead", lead])
        .args(["--monitor", monitor, "--reports"])
        .arg(&dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    (child, dir)
}

/// Reads all that comes, `chunk` bytes at a time with `rest` between, as samples of each packet's
/// time; and what was said, and how long it took.
fn play(
    mut child: Child,
    dir: std::path::PathBuf,
    chunk: usize,
    rest: Duration,
) -> (Vec<[i32; SAMPLES]>, String, Duration) {
    let mut audio = child.stdout.take().unwrap();
    let mut said = child.stderr.take().unwrap();
    let saying = thread::spawn(move || {
        let mut text = String::new();
        said.read_to_string(&mut text).unwrap();
        text
    });
    let (mut taken, mut buf) = (Vec::new(), vec![0; chunk]);
    let began = Instant::now();
    loop {
        let mut n = 0;
        while n < chunk {
            match audio.read(&mut buf[n..]).unwrap() {
                0 => break,
                more => n += more,
            }
        }
        taken.extend_from_slice(&buf[..n]);
        if n < chunk {
            break;
        }
        thread::sleep(rest);
    }
    let long = began.elapsed();
    let status = child.wait().unwrap();
    let said = saying.join().unwrap();
    assert!(status.success(), "{said}");
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(taken.len() % BYTES, 0, "{said}");
    let times = taken
        .chunks(BYTES)
        .map(|b| {
            let words = b.as_chunks::<4>().0;
            std::array::from_fn(|i| {
                let w = i32::from_le_bytes(words[i]);
                assert_eq!(w & 0xff, 0, "a 24-bit sample is in the top of its word");
                w >> 8
            })
        })
        .collect();
    (times, said, long)
}

/// The number after `name` in the report.
fn count(said: &str, name: &str) -> u64 {
    let line = said.lines().find(|l| l.starts_with(name)).unwrap_or_else(|| panic!("no {name} in:\n{said}"));
    line[name.len()..].split_whitespace().next().unwrap().parse().unwrap()
}

/// The packets whose time wasn't silent.
fn heard(times: &[[i32; SAMPLES]]) -> Vec<u64> {
    (0..times.len() as u64).filter(|&k| times[k as usize] != [0; SAMPLES]).collect()
}

#[test]
fn null_read_in_bursts_is_silence() {
    let the_box = Box_::start(Process::Invert);
    let (child, dir) = sending(the_box.at, "null", "1s", "200ms", "bursts");
    // Twenty milliseconds at a time.
    let (times, said, long) = play(child, dir, 20 * BYTES, Duration::from_millis(20));
    assert_eq!(times.len(), 1000, "{said}");
    assert!(long >= Duration::from_millis(900), "{long:?}");
    assert_eq!(count(&said, "packets lost:") + count(&said, "packets late:"), heard(&times).len() as u64);
    assert_eq!(heard(&times), [] as [u64; 0], "{said}");
    assert!(said.contains("PASS:"), "{said}");
    assert!(said.contains("monitoring, null"), "{said}");
}

#[test]
fn null_read_slowly_is_silence_and_nothing_runs_ahead_of_the_reader() {
    let the_box = Box_::start(Process::Invert);
    let (child, dir) = sending(the_box.at, "null", "300ms", "100ms", "slowly");
    // A third of the speed it would be played at.
    let (times, said, long) = play(child, dir, BYTES, Duration::from_millis(3));
    assert_eq!(times.len(), 300, "{said}");
    assert!(long >= Duration::from_millis(850), "{long:?}");
    assert_eq!(heard(&times), [] as [u64; 0], "{said}");
    assert_eq!(count(&said, "frames sent:"), 300 * FRAMES as u64);
}

#[test]
fn in_null_what_is_heard_is_what_was_counted_lost_or_late() {
    let the_box = Box_::start(Process::Invert);
    let relay = Relay::start(
        the_box.at,
        |k| k != 100,
        |k| match k {
            0 | 301 | 302 => Fault::Drop,
            500 => Fault::Delay(Duration::from_secs(1)),
            _ => Fault::Pass,
        },
    );
    let (child, dir) = sending(relay.at, "null", "700ms", "200ms", "counted");
    let (times, said, _) = play(child, dir, 20 * BYTES, Duration::from_millis(20));
    assert_eq!(heard(&times), [0, 100, 301, 302, 500], "{said}");
    assert_eq!((count(&said, "packets lost:"), count(&said, "packets late:")), (4, 1), "{said}");
    // What is heard where nothing came back is the dry.
    let mut noise = Source::noise(1, QUIET);
    let mut dry = [0; PAYLOAD];
    for (k, time) in times.iter().enumerate().take(101) {
        noise.next(&mut dry).unwrap();
        if k == 0 || k == 100 {
            assert_eq!(*time, samples(&dry), "packet {k}");
        }
    }
}

#[test]
fn split_has_dry_on_the_left_and_its_inverse_on_the_right() {
    let the_box = Box_::start(Process::Invert);
    let (child, dir) = sending(the_box.at, "split", "200ms", "150ms", "split");
    let (times, said, _) = play(child, dir, 10 * BYTES, Duration::from_millis(10));
    assert_eq!(times.len(), 200, "{said}");
    let mut noise = Source::noise(1, QUIET);
    let mut dry = [0; PAYLOAD];
    for time in &times {
        noise.next(&mut dry).unwrap();
        let dry = samples(&dry);
        for f in 0..FRAMES {
            assert_eq!((time[2 * f], time[2 * f + 1]), (dry[2 * f], -dry[2 * f]));
        }
    }
}

#[test]
fn a_player_that_goes_away_ends_the_run_with_its_report() {
    let the_box = Box_::start(Process::Invert);
    let (mut child, dir) = sending(the_box.at, "null", "1m", "100ms", "gone");
    let mut audio = child.stdout.take().unwrap();
    audio.read_exact(&mut [0; 100 * BYTES]).unwrap();
    drop(audio);
    let out = child.wait_with_output().unwrap();
    let said = String::from_utf8(out.stderr).unwrap();
    assert!(out.status.success(), "{said}");
    assert!(said.contains("the output took no more"), "{said}");
    assert_eq!(
        std::fs::read_to_string(dir.join("a67-return-001.txt")).map(|t| said.ends_with(&t)).ok(),
        Some(true)
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_reader_that_keeps_no_pace_ends_the_run_before_much_is_sent() {
    let the_box = Box_::start(Process::Invert);
    let (mut child, dir) = sending(the_box.at, "null", "1m", "100ms", "flood");
    let mut audio = child.stdout.take().unwrap();
    // As fast as it comes, to the end of it.
    let taking = thread::spawn(move || std::io::copy(&mut audio, &mut std::io::sink()).unwrap());
    let out = child.wait_with_output().unwrap();
    let taken = taking.join().unwrap();
    let said = String::from_utf8(out.stderr).unwrap();
    assert!(!out.status.success(), "{said}");
    assert!(said.contains("the output set no pace"), "{said}");
    assert!(taken <= 4000 * BYTES as u64, "{taken}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn monitoring_into_what_takes_audio_at_no_pace_is_refused() {
    let out = Command::new(env!("CARGO_BIN_EXE_a67-return"))
        .args(["send", "--to", "127.0.0.1:9", "--noise", "--for", "1s", "--monitor", "null"])
        .stdout(Stdio::null())
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("pipe it into a player"));
}
