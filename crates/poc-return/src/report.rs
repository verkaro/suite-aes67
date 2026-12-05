//! What a run saw, said in words, and kept in a new file.

use std::fmt::Write as _;
use std::fs::{File, OpenOptions};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::audio::{FRAMES, PACKET, Process};
use crate::monitor::Monitor;
use crate::run::Take;
use crate::send::{Ended, Outcome, Pace, Plan, ahead};
use crate::stats::Spread;

/// What is said of the run that its outcome doesn't hold.
pub struct About<'a> {
    pub plan: &'a Plan,
    /// What A played.
    pub source: String,
    /// What was monitored, if it was.
    pub monitor: Option<Monitor>,
    /// When it began, as read.
    pub began: String,
}

fn ms(d: Duration) -> String {
    format!("{:.2}", d.as_secs_f64() * 1000.0)
}

/// Rounded up, so that a lead said to be enough is.
fn ms_up(nanos: i64) -> String {
    format!("{:.2}", (nanos as f64 / 10_000.0).ceil() / 100.0)
}

fn row(text: &mut String, name: &str, spread: Option<Spread>) {
    let _ = match spread {
        Some(s) => writeln!(
            text,
            "  {name:<20}{:>10}{:>10}{:>10}{:>10}{:>10}{:>10}",
            s.count,
            ms(s.least),
            ms(s.median),
            ms(s.p99),
            ms(s.p999),
            ms(s.greatest)
        ),
        None => writeln!(text, "  {name:<20}{:>10}", 0),
    };
}

/// The least lead that would have had nothing late, in nanoseconds: the lead used, less the
/// least time any return had to spare. Paced by an output, its chunks are in it, and it holds
/// as far as they stay as they were.
pub fn least_lead(plan: &Plan, o: &Outcome) -> Option<i64> {
    let lead = match plan.pace {
        Pace::Output => ahead(plan.lead) as i64 * PACKET.as_nanos() as i64,
        _ => plan.lead.as_nanos() as i64,
    };
    o.figures.least_spare.map(|spare| (lead - spare).max(0))
}

/// Packets missing between the first and the last return of some sender: lost, since the box was
/// taking the source then.
fn missing_in_takes(o: &Outcome) -> u64 {
    o.takes.iter().map(Take::missing).sum()
}

/// A patched run's verdict. What had no return outside the takes was not taken, or lost at an
/// edge of one: A can't tell which.
fn patched_verdict(o: &Outcome, lead: &str, needed: &str) -> String {
    let c = &o.counts;
    let outside = c.lost().saturating_sub(missing_in_takes(o));
    let takes = match o.takes.len() {
        1 => "1 take".into(),
        n => format!("{n} takes"),
    };
    let mut v = match (missing_in_takes(o), c.late) {
        (0, 0) => format!(
            "PASS: in {takes}, every return was exact, in its place and in time. This run needed a lead \
             of {needed} ms at least."
        ),
        (0, late) => format!(
            "LATE: in {takes}, every return was exact, but {late} came after their time at a lead of \
             {lead} ms. This run needed {needed} ms at least."
        ),
        (missing, late) => format!(
            "NOT A PASS: {missing} packets were missing within {takes}; {late} came after their time. \
             What did come back was exact."
        ),
    };
    let _ = write!(v, " {outside} had no return outside the takes: not taken then, or lost at an edge.");
    v
}

/// The run in plain words.
pub fn verdict(about: &About, o: &Outcome) -> String {
    let c = &o.counts;
    let mut v = String::new();
    // A run that was never at a pace says nothing of the network.
    if o.ended == Ended::Unpaced {
        return "NOT MEASURED: the output set no pace, so the run was ended. Pipe it into a player.".into();
    }
    if let Ended::Restarted(why) = &o.ended {
        let patched = match about.plan.patched {
            true => "",
            false => " (a box with a control port does this at a change: send with --patched)",
        };
        let _ = write!(v, "The run ended early: {why}{patched}. Until then: ");
    }
    let needed = least_lead(about.plan, o).map(ms_up).unwrap_or_default();
    let lead = ms(about.plan.lead);
    if c.given == 0 {
        v.push_str("nothing to judge: no packet's time had come.");
    } else if c.returned == 0 && about.plan.patched {
        v.push_str("NOTHING CAME BACK: the box never took this source, or isn't there.");
    } else if c.returned == 0 {
        let _ = write!(
            v,
            "FAIL: nothing came back. Is `a67-return box` running at {}, and its port open?",
            about.plan.to
        );
    } else if about.plan.patched && c.wrong == 0 {
        v.push_str(&patched_verdict(o, &lead, &needed));
    } else if c.wrong > 0 {
        let _ = write!(
            v,
            "FAIL: {} returns weren't what was expected, the first at frame {}.",
            c.wrong,
            c.first_wrong.unwrap_or(0)
        );
        if c.unprocessed == c.wrong {
            v.push_str(" They came back just as they went: is the box on --process thru?");
        }
    } else if c.lost() > 0 {
        let _ = write!(
            v,
            "NOT A PASS: {} packets never came back, and no lead would have had them. What did come back \
             was exact",
            c.lost()
        );
        let _ = match c.late {
            0 => write!(v, " and in time."),
            n => write!(v, "; {n} came after their time at a lead of {lead} ms, and {needed} ms was needed."),
        };
    } else if c.late > 0 {
        let _ = write!(
            v,
            "LATE: every frame came back exactly, but {} packets came after their time at a lead of {lead} \
             ms. This run needed {needed} ms at least.",
            c.late
        );
    } else {
        let _ = write!(
            v,
            "PASS: every frame sent came back, exactly as expected, in its place and in time. This run \
             needed a lead of {needed} ms at least."
        );
    }
    v
}

/// The report, as printed and kept.
pub fn render(about: &About, o: &Outcome) -> String {
    let (plan, c) = (about.plan, &o.counts);
    let mut t = String::new();
    let pace = match (plan.pace, about.monitor) {
        (Pace::Clock, _) => "this machine's monotonic clock".into(),
        (Pace::Output, Some(m)) => format!("the output's backpressure (monitoring, {})", m.name()),
        (Pace::Output, None) => "the output's backpressure".into(),
        (Pace::Unpaced, _) => "none".into(),
    };
    let expected = match plan.expect {
        Process::Invert => "the inverse of what was sent",
        Process::Thru => "what was sent",
    };
    let ended = match &o.ended {
        Ended::Complete => "its length or its source reached".to_string(),
        Ended::Stopped => "stopped".into(),
        Ended::Restarted(_) => "the box started again".into(),
        Ended::Unpaced => "the output took audio more than twice as fast as it plays".into(),
        Ended::Closed(why) => format!("the output took no more ({why})"),
    };
    let frames = |packets: u64| packets * FRAMES as u64;
    let _ = writeln!(t, "a67-return: a run, begun {}", about.began);
    let _ = writeln!(t, "to: {}, 48 kHz L24, 2 channels, {FRAMES}-frame packets", plan.to);
    let _ = writeln!(t, "source: {}", about.source);
    let _ = writeln!(t, "pace: {pace}");
    let _ = match plan.pace {
        Pace::Output => writeln!(t, "lead: {} ms, read ahead as {} packets", ms(plan.lead), ahead(plan.lead)),
        _ => writeln!(t, "lead: {} ms", ms(plan.lead)),
    };
    let _ = writeln!(t, "ran: {:.1} s; ended: {ended}", o.ran.as_secs_f64());
    let _ = writeln!(t);
    let _ = writeln!(t, "frames sent:       {} ({} packets)", frames(c.sent), c.sent);
    let _ = writeln!(t, "frames returned:   {} ({} packets)", frames(c.returned), c.returned);
    let exact = match (c.returned, c.wrong) {
        (_, n) if n > 0 => {
            format!("no: {n} returns weren't, the first at frame {}", c.first_wrong.unwrap_or(0))
        }
        (0, _) => "nothing returned".into(),
        _ => "yes".into(),
    };
    let _ = writeln!(t, "every returned frame exactly {expected}: {exact}");
    if c.given < c.sent {
        let _ = writeln!(t, "packets whose time came: {} (the rest are not judged)", c.given);
    }
    if plan.patched {
        let _ = writeln!(t, "packets with no return: {} (not taken then, or lost)", c.lost());
        let _ = writeln!(t, "takes: {}, each a new sender of the box's", o.takes.len());
        let at = |packet: u64| (PACKET.as_secs_f64() * packet as f64 * 10.0).round() / 10.0;
        for (n, take) in o.takes.iter().enumerate() {
            let _ = writeln!(
                t,
                "  {}: from {} s to {} s of the source, {} packets back, {} missing within",
                n + 1,
                at(take.from),
                at(take.to + 1),
                take.back,
                take.missing()
            );
        }
    } else {
        let _ = writeln!(t, "packets lost:       {}", c.lost());
    }
    let _ = writeln!(t, "packets late:       {} (at this lead)", c.late);
    let _ = writeln!(t, "packets reordered:  {} (came back after a later one had)", c.reordered);
    let _ = writeln!(t, "packets duplicated: {}", c.duplicated);
    if c.stray + c.stale > 0 {
        let _ =
            writeln!(t, "set aside: {} that returned nothing sent, {} too old to compare", c.stray, c.stale);
    }
    if let Some(why) = &o.unsent_why {
        let _ = writeln!(t, "packets this machine couldn't send: {} ({why})", o.unsent);
    }
    if plan.pace == Pace::Clock {
        let _ = writeln!(t, "its own sends were at most {} ms behind its clock", ms(o.behind));
    }
    let _ = writeln!(t);
    let _ = writeln!(
        t,
        "{:<22}{:>10}{:>10}{:>10}{:>10}{:>10}{:>10}",
        "round trip, ms", "packets", "least", "median", "99th", "99.9th", "greatest"
    );
    row(&mut t, "whole run", o.figures.whole);
    let (window, twice) = (span(plan.window), span(2 * plan.window));
    match &o.figures.ends {
        Some([first, last]) => {
            for (name, w) in [("first", first), ("last", last)] {
                row(&mut t, &format!("{name} {window}"), w.spread);
                let _ = writeln!(t, "  {:<20}lost {}, late {}", "", w.lost, w.late);
            }
        }
        None => {
            let _ = writeln!(t, "  (shorter than {twice}, so its first and last {window} aren't told apart)");
        }
    }
    let _ = writeln!(t);
    if let Some(spare) = o.figures.least_spare {
        // Rounded down: what was to spare, or by how much it was missed.
        let _ = writeln!(t, "least time to spare: {:.2} ms", (spare as f64 / 10_000.0).floor() / 100.0);
    }
    match least_lead(plan, o) {
        Some(needed) => {
            let lost = if c.lost() > 0 && !plan.patched { " (of those that came back)" } else { "" };
            let _ = writeln!(t, "least lead with nothing late: {} ms{lost}", ms_up(needed));
        }
        None => {
            let _ = writeln!(t, "least lead with nothing late: not known");
        }
    }
    let _ = writeln!(t);
    let _ = writeln!(t, "{}", verdict(about, o));
    t
}

/// The time that many packets last, as read.
fn span(packets: u64) -> String {
    let ms = packets * PACKET.as_millis() as u64;
    if ms.is_multiple_of(60_000) {
        format!("{} min", ms / 60_000)
    } else {
        format!("{} s", ms as f64 / 1000.0)
    }
}

const STEM: &str = "a67-return-";

/// A new file for a report in `dir`, numbered on from the highest there, and never over one.
pub fn new_file(dir: &Path) -> Result<(PathBuf, File), String> {
    let said = |e: std::io::Error| format!("a report in {}: {e}", dir.display());
    let mut number = 0u32;
    for entry in dir.read_dir().map_err(said)? {
        let name = entry.map_err(said)?.file_name();
        let found =
            name.to_str().and_then(|n| n.strip_prefix(STEM)?.strip_suffix(".txt")?.parse::<u32>().ok());
        number = number.max(found.unwrap_or(0));
    }
    loop {
        number = number.checked_add(1).ok_or("the reports' numbers have run out")?;
        let path = dir.join(format!("{STEM}{number:03}.txt"));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(said(e)),
        }
    }
}
