//! Whose return is whose. A announces its source, and B its return, with a line of our own in the
//! return's description naming the source: `a=a67-return-of:` with the source's address and
//! session name. AES67 has nothing for it that is known here.
//!
//! In this proof announcements go by unicast to an address given on the command line, never to
//! SAP's group, where a machine's own PipeWire listens. A sends its own to B as well, from the
//! address and port its audio comes from, which is how B knows what a source is called.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use a67_send::Session;
use a67_wire::{Announcement, announcement};

use crate::audio::{CHANNELS, PAYLOAD_TYPE, RATE};

/// How often an announcement is sent: far oftener than SAP's usual, so that a list is soon made.
pub const EVERY: Duration = Duration::from_secs(1);

const RETURN_OF: &str = "a67-return-of:";

/// The session of one of this proof's streams, from `origin` to `to`.
pub fn session(name: &str, origin: Ipv4Addr, to: SocketAddrV4, id: u32) -> Session {
    Session {
        name: name.into(),
        origin,
        to,
        payload_type: PAYLOAD_TYPE,
        rate: RATE,
        channels: CHANNELS,
        id,
        version: 1,
        attributes: vec!["ptime:1".into()],
    }
}

/// The line that says a session is the return of the source called `name` from `address`.
pub fn return_of(address: Ipv4Addr, name: &str) -> String {
    format!("{RETURN_OF}{address} {name}")
}

/// Which source an announcement says it is the return of.
pub fn source_of(a: &Announcement) -> Option<(Ipv4Addr, &str)> {
    let (address, name) = a.attributes.iter().find_map(|l| l.strip_prefix(RETURN_OF))?.split_once(' ')?;
    Some((address.parse().ok()?, name))
}

type Key = (Option<Ipv4Addr>, String, Option<Ipv4Addr>, Option<u16>);

/// What has been announced and not since ended.
#[derive(Debug, Default)]
pub struct Heard(BTreeMap<Key, Announcement>);

impl Heard {
    pub fn take(&mut self, packet: &[u8]) {
        let Some(a) = announcement(packet) else { return };
        let key = (a.origin, a.name.clone(), a.group, a.port);
        if a.deleted {
            self.0.remove(&key);
        } else {
            self.0.insert(key, a);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Each source with its returns under it, and then the returns whose source isn't here.
    pub fn list(&self) -> String {
        let said = |a: &Announcement| {
            let from = a.origin.map_or("?".into(), |o| o.to_string());
            let to = match (a.group, a.port) {
                (Some(g), Some(p)) => format!("{g}:{p}"),
                _ => "?".into(),
            };
            format!("\"{}\" from {from} to {to}, {}", a.name, a.rtpmap.as_deref().unwrap_or("?"))
        };
        let (returns, sources): (Vec<_>, Vec<_>) = self.0.values().partition(|a| source_of(a).is_some());
        let mut text = String::new();
        let mut placed = vec![false; returns.len()];
        for s in &sources {
            text.push_str(&format!("source {}\n", said(s)));
            let mut any = false;
            for (r, placed) in returns.iter().zip(&mut placed) {
                if source_of(r).is_some_and(|(at, name)| s.origin == Some(at) && s.name == name) {
                    text.push_str(&format!("  its return {}\n", said(r)));
                    (*placed, any) = (true, true);
                }
            }
            if !any {
                text.push_str("  no return announced\n");
            }
        }
        for (r, _) in returns.iter().zip(placed).filter(|(_, placed)| !placed) {
            let (at, name) = source_of(r).expect("a return names its source");
            text.push_str(&format!(
                "return {}\n  of \"{name}\" from {at}, which isn't announced here\n",
                said(r)
            ));
        }
        text
    }
}

/// Takes in what is announced to `socket`, for `long` or until `stop`.
pub fn listen(socket: &UdpSocket, long: Duration, stop: &AtomicBool) -> Result<Heard, String> {
    socket.set_read_timeout(Some(Duration::from_millis(100))).map_err(|e| e.to_string())?;
    let (mut heard, mut buf) = (Heard::default(), [0u8; 2048]);
    let start = Instant::now();
    while start.elapsed() < long && !stop.load(Ordering::SeqCst) {
        match socket.recv(&mut buf) {
            Ok(n) => heard.take(&buf[..n]),
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                ) => {}
            Err(e) => return Err(format!("listening: {e}")),
        }
    }
    Ok(heard)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn from_a(name: &str, port: u16) -> Session {
        session(name, Ipv4Addr::new(192, 0, 2, 1), "192.0.2.2:5104".parse().unwrap(), port.into())
    }

    fn from_b(of: &str, port: u16) -> Session {
        let to = SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 1), port);
        let mut s = session("box", Ipv4Addr::new(192, 0, 2, 2), to, port.into());
        s.attributes.push(return_of(Ipv4Addr::new(192, 0, 2, 1), of));
        s
    }

    #[test]
    fn each_return_is_listed_under_its_source() {
        let mut heard = Heard::default();
        for s in [from_a("drums", 1), from_b("room mics", 2), from_a("room mics", 3), from_b("gone", 4)] {
            heard.take(&s.announcement().unwrap());
        }
        assert_eq!(
            heard.list(),
            "source \"drums\" from 192.0.2.1 to 192.0.2.2:5104, L24/48000/2\n\
             \x20 no return announced\n\
             source \"room mics\" from 192.0.2.1 to 192.0.2.2:5104, L24/48000/2\n\
             \x20 its return \"box\" from 192.0.2.2 to 192.0.2.1:2, L24/48000/2\n\
             return \"box\" from 192.0.2.2 to 192.0.2.1:4, L24/48000/2\n\
             \x20 of \"gone\" from 192.0.2.1, which isn't announced here\n"
        );
        for s in [from_a("drums", 1), from_b("room mics", 2), from_a("room mics", 3), from_b("gone", 4)] {
            heard.take(&s.deletion().unwrap());
        }
        assert!(heard.is_empty());
    }
}
