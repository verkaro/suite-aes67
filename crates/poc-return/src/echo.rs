//! B: every packet processed and sent back to the address and port it came from, with the
//! timestamp it came with, under B's own SSRC and sequence numbers. B has no clock: what arrives
//! is all that moves it, and with nothing kept between packets it waits to reorder nothing.
//!
//! A source that has said what it's called, by an announcement from the address its audio comes
//! from, has its return announced ([`crate::pairing`]).
//!
//! With a control port ([`crate::patch`]) only the source taken gets a return, under a new SSRC
//! at each change.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use a67_send::{Packer, Session};
use a67_wire::{Count, announcement, header};

use crate::audio::{CHANNELS, PAYLOAD_TYPE, Process};
use crate::pairing::{self, EVERY};
use crate::patch::{self, Patch};
use crate::sys;

/// A source this long without a packet or an announcement has stopped, and what it sent is said.
const QUIET: Duration = Duration::from_secs(2);

/// What B calls its returns, and where it announces them.
#[derive(Debug, Clone)]
pub struct Announcing {
    pub name: String,
    pub to: SocketAddrV4,
}

struct Source {
    count: Count,
    /// When anything last came from it.
    heard: Instant,
    /// What it calls itself, if it has said.
    name: Option<String>,
    /// Its return's session number.
    id: u32,
    /// Its return as last announced, and when.
    announced: Option<(Session, Instant)>,
}

impl Source {
    fn new() -> Source {
        Source {
            count: Count::default(),
            heard: Instant::now(),
            name: None,
            id: sys::chance(),
            announced: None,
        }
    }

    fn summary(&self, from: SocketAddr) -> String {
        let c = &self.count;
        format!(
            "{from} stopped: {} packets taken, {} skipped over by sequence number, {} late or twice, {} \
             unusable",
            c.packets, c.lost, c.late, c.malformed
        )
    }
}

/// The address a packet to `to` goes from, when the socket's own doesn't say.
fn from_here(socket: &UdpSocket, to: SocketAddr) -> Option<Ipv4Addr> {
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(a) if !a.is_unspecified() => Some(a),
        _ => {
            let probe = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
            probe.connect(to).ok()?;
            match probe.local_addr().ok()?.ip() {
                IpAddr::V4(a) => Some(a),
                IpAddr::V6(_) => None,
            }
        }
    }
}

/// B's side of the pairing: a source's return announced while the source has a name and has sent
/// audio, and said to have ended when that stops being so.
struct Announcer<'a> {
    socket: &'a UdpSocket,
    to: Option<&'a Announcing>,
    failed: bool,
}

impl Announcer<'_> {
    fn send(&mut self, packet: Result<Vec<u8>, String>, say: &mut dyn FnMut(&str)) {
        let Some(a) = self.to else { return };
        let sent = packet.and_then(|p| self.socket.send_to(&p, a.to).map_err(|e| e.to_string()));
        if let Err(e) = sent
            && !std::mem::replace(&mut self.failed, true)
        {
            say(&format!("announcing to {}: {e} (said once)", a.to));
        }
    }

    /// Announces the return to `from`, if it's due.
    fn keep(&mut self, from: SocketAddr, source: &mut Source, say: &mut dyn FnMut(&str)) {
        let (Some(a), SocketAddr::V4(to)) = (self.to, from) else { return };
        if source.announced.as_ref().is_some_and(|(_, at)| at.elapsed() < EVERY) {
            return;
        }
        let Some(name) = source.name.as_deref().filter(|_| source.count.packets > 0) else { return };
        let Some(here) = from_here(self.socket, from) else { return };
        let mut session = pairing::session(&a.name, here, to, source.id);
        session.attributes.push(pairing::return_of(*to.ip(), name));
        self.send(session.announcement(), say);
        source.announced = Some((session, Instant::now()));
    }

    fn end(&mut self, source: &mut Source, say: &mut dyn FnMut(&str)) {
        if let Some((session, _)) = source.announced.take() {
            self.send(session.deletion(), say);
        }
    }
}

/// Serves on `socket` until `stop`, saying through `say` who comes and goes, and announcing each
/// return as `announce` says. With a `control` port, what is taken is changed there.
pub fn serve(
    socket: &UdpSocket,
    process: Process,
    announce: Option<&Announcing>,
    control: Option<&TcpListener>,
    stop: &AtomicBool,
    say: &mut dyn FnMut(&str),
) -> Result<(), String> {
    // A version of four figures to begin with: easy to type, and seldom the one before a restart.
    let patch = control.map(|_| Mutex::new(Patch::new(u64::from(1000 + sys::chance() % 9000), sys::date())));
    let done = AtomicBool::new(false);
    thread::scope(|scope| {
        let port = match (control, &patch) {
            (Some(listener), Some(patch)) => {
                let done = &done;
                Some(scope.spawn(move || patch::serve(listener, patch, done)))
            }
            _ => None,
        };
        let echoed = echo(socket, process, announce, patch.as_ref(), stop, say);
        done.store(true, Ordering::SeqCst);
        let kept = port.map_or(Ok(()), |p| p.join().expect("the control port panicked"));
        echoed.and(kept)
    })
}

/// A new sender of returns: another SSRC than `before`.
fn packer(before: Option<u32>) -> Packer {
    let mut ssrc = sys::chance();
    while Some(ssrc) == before {
        ssrc = sys::chance();
    }
    Packer::new(PAYLOAD_TYPE, ssrc, sys::chance() as u16)
}

fn locked(patch: &Mutex<Patch>) -> MutexGuard<'_, Patch> {
    patch.lock().expect("the control port panicked")
}

fn echo(
    socket: &UdpSocket,
    process: Process,
    announce: Option<&Announcing>,
    patch: Option<&Mutex<Patch>>,
    stop: &AtomicBool,
    say: &mut dyn FnMut(&str),
) -> Result<(), String> {
    sys::room(socket);
    socket.set_read_timeout(Some(Duration::from_millis(100))).map_err(|e| e.to_string())?;
    let mut packer = self::packer(None);
    // With a patch: its version as last acted on, and where the source it takes is.
    let mut version = patch.map(|p| locked(p).version());
    let mut taken: Option<SocketAddr> = None;
    let mut sources: HashMap<SocketAddr, Source> = HashMap::new();
    let mut announcer = Announcer { socket, to: announce, failed: false };
    let (mut buf, mut audio, mut out) = ([0u8; 2048], Vec::new(), Vec::new());
    let mut swept = Instant::now();
    let mut failed = false;
    while !stop.load(Ordering::SeqCst) {
        let received = socket.recv_from(&mut buf);
        // A change made at the control port is acted on before anything else is sent.
        let change = patch.and_then(|patch| {
            let p = locked(patch);
            (version != Some(p.version())).then(|| (p.version(), p.takes(), p.taken().map(|t| t.at)))
        });
        if let Some((now, takes, at)) = change {
            (version, taken) = (Some(now), at);
            say(&format!("version {now}: {takes}"));
            packer = self::packer(Some(packer.ssrc()));
            for (&from, source) in &mut sources {
                announcer.end(source, say);
                source.id = sys::chance();
                if taken == Some(from) {
                    announcer.keep(from, source, say);
                }
            }
        }
        match received {
            Ok((n, from)) => {
                let packet = &buf[..n];
                // Its own packets sent back to it would go round for ever.
                if let Some(h) = header(packet)
                    && h.ssrc != packer.ssrc()
                {
                    let source = sources.entry(from).or_insert_with(Source::new);
                    if source.count.packets == 0 {
                        let name = source.name.as_ref().map_or(String::new(), |n| format!(", \"{n}\""));
                        let hears = if patch.is_some() { "hearing" } else { "taking from" };
                        say(&format!("{hears} {from}{name}"));
                        if let Some(patch) = patch {
                            locked(patch).hear(from, source.name.as_deref());
                        }
                    }
                    source.heard = Instant::now();
                    source.count.packet(packet, CHANNELS, source.heard);
                    let payload = &packet[h.payload..];
                    let wanted = patch.is_none() || taken == Some(from);
                    if wanted && !payload.is_empty() && payload.len().is_multiple_of(CHANNELS * 3) {
                        audio.clear();
                        audio.extend_from_slice(payload);
                        process.apply(&mut audio);
                        packer.packet_l24(h.timestamp, &audio, &mut out);
                        if let Err(e) = socket.send_to(&out, from)
                            && !std::mem::replace(&mut failed, true)
                        {
                            say(&format!("sending to {from}: {e} (said once)"));
                        }
                    }
                    // After the audio, which waits for nothing.
                    if wanted {
                        announcer.keep(from, source, say);
                    }
                } else if let Some(a) = announcement(packet) {
                    if !a.deleted {
                        let source = sources.entry(from).or_insert_with(Source::new);
                        source.heard = Instant::now();
                        source.name = Some(patch::shown(&a.name));
                        if let Some(patch) = patch {
                            locked(patch).hear(from, source.name.as_deref());
                        }
                        if patch.is_none() || taken == Some(from) {
                            announcer.keep(from, source, say);
                        }
                    } else if let Some(source) = sources.get_mut(&from) {
                        source.name = None;
                        announcer.end(source, say);
                        if let Some(patch) = patch {
                            locked(patch).hear(from, None);
                        }
                    }
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                ) => {}
            Err(e) => return Err(format!("receiving: {e}")),
        }
        if swept.elapsed() >= Duration::from_millis(100) {
            swept = Instant::now();
            sources.retain(|&from, s| {
                let quiet = s.heard.elapsed() >= QUIET;
                if quiet {
                    announcer.end(s, say);
                    if s.count.packets > 0 {
                        say(&s.summary(from));
                    }
                    if let Some(patch) = patch {
                        locked(patch).lose(from);
                    }
                }
                !quiet
            });
        }
    }
    for (&from, s) in &mut sources {
        announcer.end(s, say);
        if s.count.packets > 0 {
            say(&s.summary(from));
        }
    }
    Ok(())
}
