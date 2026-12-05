//! Which source the box takes, and who may change it: the box's control port. It takes nothing
//! until told, and one source at a time. The patch has a version; a change names the version it
//! began from, and a stale one is refused, nothing changed, with who changed it, when, and what
//! is taken now (the family's revision rule). The few lines are the proof's own (Warren,
//! 2026-12-05), not `as-serve`'s.
//!
//! One connection, one question, over TCP, for a network you trust: `who USER@HOST`, which only
//! claims, then `look` or `take NAME since VERSION`. Without a `who`, a client may only look.
//! The answer is a line `ok` or `refused`, then words, and the connection is closed.

use std::collections::BTreeMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, SocketAddrV4, TcpListener, TcpStream};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crate::sys;

/// The longest a question may be, and how long one is waited for.
const LONGEST: usize = 1024;
const PATIENCE: Duration = Duration::from_secs(2);

/// The source taken: whatever comes from `at`, called `name` when it was taken.
#[derive(Debug, Clone, PartialEq)]
pub struct Taken {
    pub at: SocketAddr,
    pub name: String,
}

#[derive(Debug)]
pub struct Patch {
    /// Moves on at each change. It starts somewhere new each time the box does, so that a
    /// version from before a restart is stale.
    version: u64,
    taken: Option<Taken>,
    /// Who last changed it, and when.
    changed: Option<(String, String)>,
    started: String,
    /// The sources heard now, and what each calls itself.
    heard: BTreeMap<SocketAddr, Option<String>>,
}

/// A name as it can be shown: it came off the network.
pub fn shown(name: &str) -> String {
    name.chars().map(|c| if c.is_control() { '?' } else { c }).collect()
}

impl Patch {
    pub fn new(version: u64, started: String) -> Patch {
        Patch { version, taken: None, changed: None, started, heard: BTreeMap::new() }
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn taken(&self) -> Option<&Taken> {
        self.taken.as_ref()
    }

    /// Notes a source heard, and its name if it has said one.
    pub fn hear(&mut self, at: SocketAddr, name: Option<&str>) {
        self.heard.insert(at, name.map(shown));
    }

    pub fn lose(&mut self, at: SocketAddr) {
        self.heard.remove(&at);
    }

    /// What is taken, in words.
    pub fn takes(&self) -> String {
        match &self.taken {
            Some(t) => {
                let gone = if self.heard.contains_key(&t.at) { "" } else { ", which isn't heard now" };
                format!("takes \"{}\" at {}{gone}", t.name, t.at)
            }
            None => "takes nothing".into(),
        }
    }

    fn last_change(&self) -> String {
        match &self.changed {
            Some((who, when)) => format!("by {who} at {when}"),
            None => format!("by the box's start at {}", self.started),
        }
    }

    /// The patch as it is now.
    pub fn look(&self) -> String {
        let mut text =
            format!("version {}\n{}, changed {}\n", self.version, self.takes(), self.last_change());
        if self.heard.is_empty() {
            text.push_str("no source is heard\n");
        } else {
            text.push_str("sources heard:\n");
        }
        for (&at, name) in &self.heard {
            let name = name.as_ref().map_or("unnamed".into(), |n| format!("\"{n}\""));
            let taken = if self.taken.as_ref().is_some_and(|t| t.at == at) { " (taken)" } else { "" };
            text.push_str(&format!("  {name} at {at}{taken}\n"));
        }
        text
    }

    /// Takes the source called `name`, as asked by `who` at `when`, of the patch as it was at
    /// `since`. An error, with nothing changed, if it has changed since or there isn't just one
    /// such source.
    pub fn take(&mut self, name: &str, since: u64, who: &str, when: &str) -> Result<String, String> {
        if since != self.version {
            return Err(format!(
                "the patch changed since you began, {}: look at it again, then take\nnothing changed: \
                 version {}, the box {}\n",
                self.last_change(),
                self.version,
                self.takes()
            ));
        }
        let found: Vec<_> =
            self.heard.iter().filter(|(_, n)| n.as_deref() == Some(name)).map(|(&at, _)| at).collect();
        let at = match found[..] {
            [at] => at,
            [] => return Err(format!("no source called \"{}\" is heard\n{}", shown(name), self.look())),
            _ => {
                return Err(format!(
                    "{} sources are called \"{}\": name them apart\n{}",
                    found.len(),
                    shown(name),
                    self.look()
                ));
            }
        };
        let wanted = Taken { at, name: name.into() };
        if self.taken.as_ref() != Some(&wanted) {
            self.taken = Some(wanted);
            self.version += 1;
            self.changed = Some((who.into(), when.into()));
        }
        Ok(self.look())
    }

    /// Answers one line of a client's, who has said it is `who` if it has. `None` after a line
    /// that has no answer of its own.
    pub fn answer(
        &mut self,
        who: &mut Option<String>,
        line: &str,
        when: &str,
    ) -> Option<Result<String, String>> {
        if let Some(name) = line.strip_prefix("who ") {
            if name.is_empty() || name.len() > 200 || name.chars().any(char::is_control) {
                return Some(Err("who is USER@HOST\n".into()));
            }
            *who = Some(name.into());
            return None;
        }
        if line == "look" {
            return Some(Ok(self.look()));
        }
        let take = line.strip_prefix("take ").and_then(|l| l.rsplit_once(" since "));
        Some(match (take, who) {
            (Some(_), None) => Err("say who you are before changing anything: you may only look\n".into()),
            (Some((name, since)), Some(who)) => match since.parse() {
                Ok(since) => self.take(name, since, who, when),
                Err(_) => Err(format!("{}: not a version\n", shown(since))),
            },
            (None, _) => Err("the box knows: who USER@HOST, look, take NAME since VERSION\n".into()),
        })
    }
}

/// Reads a client's lines until one has an answer, and gives it.
fn question(mut client: TcpStream, patch: &Mutex<Patch>) -> std::io::Result<()> {
    client.set_nonblocking(false)?;
    client.set_read_timeout(Some(Duration::from_millis(200)))?;
    client.set_write_timeout(Some(PATIENCE))?;
    let (mut got, mut buf, mut who) = (Vec::new(), [0u8; 256], None);
    let began = Instant::now();
    while got.len() <= LONGEST && began.elapsed() < PATIENCE {
        match client.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => got.extend_from_slice(&buf[..n]),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(e) => return Err(e),
        }
        while let Some(end) = got.iter().position(|&b| b == b'\n') {
            let line = String::from_utf8_lossy(&got[..end]).trim_end_matches('\r').to_string();
            got.drain(..=end);
            let date = sys::date();
            let answer = patch.lock().expect("the box panicked").answer(&mut who, &line, &date);
            if let Some(answer) = answer {
                let (word, text) = match answer {
                    Ok(text) => ("ok", text),
                    Err(text) => ("refused", text),
                };
                return client.write_all(format!("{word}\n{text}").as_bytes());
            }
        }
    }
    Ok(())
}

/// The box's side of the port: one client at a time, until `done`.
pub fn serve(listener: &TcpListener, patch: &Mutex<Patch>, done: &AtomicBool) -> Result<(), String> {
    listener.set_nonblocking(true).map_err(|e| format!("the control port: {e}"))?;
    while !done.load(Ordering::SeqCst) {
        match listener.accept() {
            // A client that goes wrong has only itself to tell.
            Ok((client, _)) => drop(question(client, patch)),
            Err(_) => thread::sleep(Duration::from_millis(20)),
        }
    }
    Ok(())
}

/// Asks the box at `control` as `who`: to look, or to take the source called `take.0` of the
/// patch as it was at version `take.1`. What it said, as an error if it refused.
pub fn ask(control: SocketAddrV4, who: &str, take: Option<(&str, u64)>) -> Result<String, String> {
    let said = |e: std::io::Error| format!("the box's control port at {control}: {e}");
    let mut stream = TcpStream::connect_timeout(&control.into(), PATIENCE * 2).map_err(said)?;
    stream.set_read_timeout(Some(PATIENCE * 2)).map_err(said)?;
    let wanted = match take {
        Some((name, since)) => format!("take {name} since {since}"),
        None => "look".into(),
    };
    stream.write_all(format!("who {who}\n{wanted}\n").as_bytes()).map_err(said)?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer).map_err(said)?;
    match answer.split_once('\n') {
        Some(("ok", text)) => Ok(text.into()),
        Some(("refused", text)) => Err(text.trim_end().into()),
        _ => Err(format!("the box's control port at {control} gave no answer")),
    }
}

/// The version in what the box said.
pub fn version(said: &str) -> Option<u64> {
    said.lines().find_map(|l| l.strip_prefix("version "))?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(port: u16) -> SocketAddr {
        SocketAddr::from(([192, 0, 2, 1], port))
    }

    fn patch() -> Patch {
        let mut p = Patch::new(40, "09:00".into());
        p.hear(at(1), Some("drums"));
        p.hear(at(2), Some("room mics"));
        p.hear(at(3), None);
        p
    }

    #[test]
    fn it_takes_nothing_until_told_and_says_what_is_heard() {
        assert_eq!(
            patch().look(),
            "version 40\ntakes nothing, changed by the box's start at 09:00\nsources heard:\n\
             \x20 \"drums\" at 192.0.2.1:1\n\x20 \"room mics\" at 192.0.2.1:2\n\x20 unnamed at 192.0.2.1:3\n"
        );
    }

    #[test]
    fn a_change_names_the_version_it_began_from_and_a_stale_one_is_refused() {
        let mut p = patch();
        let said = p.take("drums", 40, "ada@tablet", "10:02").unwrap();
        assert_eq!(version(&said), Some(41));
        assert!(said.contains("takes \"drums\" at 192.0.2.1:1, changed by ada@tablet at 10:02"), "{said}");
        let refused = p.take("room mics", 40, "bo@desk", "10:03").unwrap_err();
        assert_eq!(
            refused,
            "the patch changed since you began, by ada@tablet at 10:02: look at it again, then take\n\
             nothing changed: version 41, the box takes \"drums\" at 192.0.2.1:1\n"
        );
        assert_eq!((p.version(), p.taken().unwrap().at), (41, at(1)));
        p.take("room mics", 41, "bo@desk", "10:04").unwrap();
        assert_eq!((p.version(), p.taken().unwrap().at), (42, at(2)));
    }

    #[test]
    fn a_version_from_before_a_restart_is_stale() {
        let refused = patch().take("drums", 7, "ada@tablet", "10:00").unwrap_err();
        assert!(refused.contains("by the box's start at 09:00"), "{refused}");
    }

    #[test]
    fn what_is_not_one_source_is_refused_and_taking_the_same_again_changes_nothing() {
        let mut p = patch();
        assert!(p.take("brass", 40, "a@b", "t").unwrap_err().contains("no source called \"brass\""));
        p.hear(at(4), Some("drums"));
        assert!(p.take("drums", 40, "a@b", "t").unwrap_err().starts_with("2 sources are called"));
        p.lose(at(4));
        p.take("drums", 40, "a@b", "t").unwrap();
        p.take("drums", 41, "c@d", "u").unwrap();
        assert_eq!(p.version(), 41);
        p.lose(at(1));
        assert!(p.look().contains("takes \"drums\" at 192.0.2.1:1, which isn't heard now, changed by a@b"));
    }

    #[test]
    fn a_client_says_who_it_is_before_it_changes_anything() {
        let mut p = patch();
        let mut who = None;
        assert!(p.answer(&mut who, "look", "t").unwrap().is_ok());
        let refused = p.answer(&mut who, "take drums since 40", "t").unwrap().unwrap_err();
        assert!(refused.contains("you may only look"), "{refused}");
        assert_eq!(p.version(), 40);
        assert_eq!(p.answer(&mut who, "who ada@tablet", "t"), None);
        assert!(p.answer(&mut who, "take room mics since 40", "t").unwrap().is_ok());
        for bad in ["take drums", "take drums since x", "drop", "who "] {
            assert!(p.answer(&mut who, bad, "t").unwrap().is_err(), "{bad}");
        }
        assert_eq!(p.version(), 41);
    }
}
