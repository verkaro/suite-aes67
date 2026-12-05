//! A: packets sent, returns taken in on a thread of their own, and each packet's time called as
//! the pace says.

use std::io::ErrorKind;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use a67_send::Packer;

use crate::audio::{PACKET, PAYLOAD, PAYLOAD_TYPE, Process};
use crate::pairing::{self, EVERY};
use crate::run::{Counts, Figures, Given, LONGEST_LEAD, Run, Take, WINDOW, returns};
use crate::source::Source;
use crate::sys;

/// How long a run waits, past the last packet's time, for what is still out.
const GRACE: Duration = Duration::from_secs(1);
/// Once everything is back, how long it still listens, for copies.
const LINGER: Duration = Duration::from_millis(50);
/// Unpaced: packets out at once, few enough for a socket's room.
const IN_FLIGHT: u64 = 32;
/// Unpaced: how long a return is waited for.
const PATIENCE: Duration = Duration::from_secs(2);

/// An output that takes this many packets in under half the time they last isn't keeping a pace:
/// A would send as fast as it could be taken from, and flood the network.
const GULP: u64 = 2000;

/// What moves A.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pace {
    /// Its monotonic clock: a packet every millisecond, its time the lead after it was sent.
    Clock,
    /// Whatever hears it: A reads ahead by the lead, and each time heard, as fast as it is
    /// taken, lets one more packet go. So a sound card it is piped into leads, and nothing
    /// drifts against it. The lead is kept in the source's frames, and must cover a chunk of the
    /// player's as well as the round trip.
    Output,
    /// Nothing: as fast as the returns come back, each packet's time when its return is in. For
    /// tests; no lead is measured.
    Unpaced,
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub to: SocketAddrV4,
    /// How long after sending a packet A plays its dry copy.
    pub lead: Duration,
    /// How long to send for; `None` while the source lasts and nothing stops it.
    pub long: Option<Duration>,
    pub expect: Process,
    pub pace: Pace,
    /// The first packet's timestamp.
    pub first: u32,
    /// Packets in each end of a long run.
    pub window: u64,
    /// What the source is called: B is told, so that it can say whose its return is.
    pub name: Option<String>,
    /// Where else the source is announced.
    pub announce: Option<SocketAddrV4>,
    /// B is patched: it may take and drop this source, and returns under a new SSRC at each
    /// change, which doesn't then mean it started again.
    pub patched: bool,
}

impl Plan {
    pub fn new(to: SocketAddrV4) -> Plan {
        Plan {
            to,
            lead: Duration::from_millis(100),
            long: None,
            expect: Process::Invert,
            pace: Pace::Clock,
            first: sys::chance(),
            window: WINDOW,
            name: None,
            announce: None,
            patched: false,
        }
    }
}

/// Why a run ended.
#[derive(Debug, Clone, PartialEq)]
pub enum Ended {
    /// It was as long as asked, or its source ran out.
    Complete,
    Stopped,
    /// Whatever heard the run took no more, and why.
    Closed(String),
    /// B started again (or its timestamps jumped).
    Restarted(String),
    /// Paced by the output, which took audio more than twice as fast as it plays.
    Unpaced,
}

#[derive(Debug, Clone)]
pub struct Outcome {
    pub counts: Counts,
    /// Of a patched run: each sender's stretch of returns.
    pub takes: Vec<Take>,
    pub figures: Figures,
    /// How long it ran.
    pub ran: Duration,
    /// Paced by the clock: the furthest behind it a send fell.
    pub behind: Duration,
    pub ended: Ended,
    /// Packets that couldn't be sent, and why the first couldn't.
    pub unsent: u64,
    pub unsent_why: Option<String>,
}

/// What the two threads share.
struct State {
    run: Run,
    /// Packets whose time has been called and not yet heard.
    given: Vec<Given>,
    /// B started again.
    restarted: Option<String>,
}

impl State {
    /// Calls the time of every packet whose lead has passed by `now`.
    fn give_due(&mut self, lead: Duration, now: Instant) {
        while let Some(sent) = self.run.waiting_since()
            && sent + lead <= now
        {
            self.given.extend(self.run.give(sent + lead));
        }
    }
}

struct Shared {
    state: Mutex<State>,
    came: Condvar,
    over: AtomicBool,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("a thread of the run panicked")
    }
}

/// A's source, announced to B from the socket its audio goes from, and wherever else is asked.
struct Announced {
    to_box: UdpSocket,
    elsewhere: Option<(UdpSocket, SocketAddrV4)>,
    announcement: Vec<u8>,
    deletion: Vec<u8>,
}

impl Announced {
    fn new(
        socket: &UdpSocket,
        name: &str,
        to: SocketAddrV4,
        elsewhere: Option<SocketAddrV4>,
    ) -> Result<Announced, String> {
        let said = |e: std::io::Error| format!("announcing: {e}");
        let SocketAddr::V4(here) = socket.local_addr().map_err(said)? else {
            return Err("announcing: IPv4 only".into());
        };
        let session = pairing::session(name, *here.ip(), to, sys::chance());
        let elsewhere = match elsewhere {
            Some(at) => {
                let local = if at.ip().is_loopback() { Ipv4Addr::LOCALHOST } else { Ipv4Addr::UNSPECIFIED };
                Some((UdpSocket::bind((local, 0)).map_err(said)?, at))
            }
            None => None,
        };
        Ok(Announced {
            to_box: socket.try_clone().map_err(said)?,
            elsewhere,
            announcement: session.announcement()?,
            deletion: session.deletion()?,
        })
    }

    /// Sent once: an announcement that doesn't get there is followed by the next.
    fn send(&self, packet: &[u8]) {
        let _ = self.to_box.send(packet);
        if let Some((socket, at)) = &self.elsewhere {
            let _ = socket.send_to(packet, at);
        }
    }

    fn keep(&self, over: &AtomicBool) {
        let mut sent = Instant::now();
        while !over.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(20));
            if sent.elapsed() >= EVERY {
                sent = Instant::now();
                self.send(&self.announcement);
            }
        }
    }
}

struct Sending<'a> {
    socket: UdpSocket,
    shared: &'a Shared,
    source: Source,
    packer: Packer,
    packet: Vec<u8>,
    payload: [u8; PAYLOAD],
    index: u64,
    /// The most packets to send.
    limit: u64,
    unsent: u64,
    unsent_why: Option<String>,
    behind: Duration,
}

impl Sending<'_> {
    /// Sends the next packet, if there is one.
    fn next(&mut self) -> Result<bool, String> {
        if self.index >= self.limit || !self.source.next(&mut self.payload)? {
            return Ok(false);
        }
        let timestamp = {
            let mut state = self.shared.state();
            // Noted before it goes, so that its return can't come first.
            state.run.sent(&self.payload, Instant::now());
            state.run.timestamp(self.index)
        };
        self.packer.packet_l24(timestamp, &self.payload, &mut self.packet);
        let mut sent = self.socket.send(&self.packet);
        // An earlier packet refused at the far end is reported here, in place of this one's going.
        if sent.as_ref().is_err_and(|e| e.kind() == ErrorKind::ConnectionRefused) {
            sent = self.socket.send(&self.packet);
        }
        if let Err(e) = sent {
            self.unsent += 1;
            self.unsent_why.get_or_insert_with(|| e.to_string());
        }
        self.index += 1;
        Ok(true)
    }
}

/// Takes returns in as they come. With a `lead` (the clock's pace) it first calls the time of
/// whatever is due, so that a return is late exactly when its packet's lead had passed.
fn receive(socket: &UdpSocket, shared: &Shared, lead: Option<Duration>) {
    let mut buf = [0u8; 2048];
    while !shared.over.load(Ordering::SeqCst) {
        let Ok(n) = socket.recv(&mut buf) else { continue };
        let mut state = shared.state();
        if state.restarted.is_some() {
            continue;
        }
        // Taken with the run in hand, so that what came before a packet's time is counted so.
        let at = Instant::now();
        if let Some(lead) = lead {
            state.give_due(lead, at);
        }
        if let Err(why) = state.run.arrived(&buf[..n], at) {
            state.restarted = Some(why);
        }
        drop(state);
        shared.came.notify_all();
    }
}

/// What a run hands each packet's time to. An error ends the run.
pub type Hear<'a> = dyn FnMut(&Given) -> std::io::Result<()> + 'a;

/// Packets of read-ahead that make up a lead.
pub fn ahead(lead: Duration) -> u64 {
    (lead.as_nanos().div_ceil(PACKET.as_nanos()) as u64).max(1)
}

/// Runs A until its length, its source's end or `stop`, handing each packet's time to `hear`.
pub fn send(plan: &Plan, source: Source, stop: &AtomicBool, hear: &mut Hear) -> Result<Outcome, String> {
    if plan.lead > LONGEST_LEAD {
        return Err(format!("a lead of more than {} s isn't kept", LONGEST_LEAD.as_secs()));
    }
    let said = |e: std::io::Error| format!("{}: {e}", plan.to);
    let local = if plan.to.ip().is_loopback() { Ipv4Addr::LOCALHOST } else { Ipv4Addr::UNSPECIFIED };
    let socket = UdpSocket::bind((local, 0)).map_err(said)?;
    socket.connect(plan.to).map_err(said)?;
    socket.set_read_timeout(Some(Duration::from_millis(50))).map_err(said)?;
    sys::room(&socket);
    let mut run = Run::new(returns(plan.to), plan.first, plan.expect, plan.window);
    if plan.patched {
        run = run.patched();
    }
    let shared = Shared {
        state: Mutex::new(State { run, given: Vec::new(), restarted: None }),
        came: Condvar::new(),
        over: AtomicBool::new(false),
    };
    let receiver = socket.try_clone().map_err(said)?;
    let announced = match &plan.name {
        Some(name) => Some(Announced::new(&socket, name, plan.to, plan.announce)?),
        None => None,
    };
    // The name goes ahead of the audio.
    announced.iter().for_each(|a| a.send(&a.announcement));
    let lead = (plan.pace == Pace::Clock).then_some(plan.lead);
    thread::scope(|scope| {
        scope.spawn(|| receive(&receiver, &shared, lead));
        if let Some(announced) = &announced {
            scope.spawn(|| announced.keep(&shared.over));
        }
        let mut sending = Sending {
            socket,
            shared: &shared,
            source,
            packer: Packer::new(PAYLOAD_TYPE, sys::chance(), sys::chance() as u16),
            packet: Vec::new(),
            payload: [0; PAYLOAD],
            index: 0,
            limit: plan.long.map_or(u64::MAX, |d| d.as_nanos().div_ceil(PACKET.as_nanos()) as u64),
            unsent: 0,
            unsent_why: None,
            behind: Duration::ZERO,
        };
        let began = Instant::now();
        let mut closed = None;
        let mut heard = |g: &Given| {
            if closed.is_none() {
                closed = hear(g).err().map(|e| e.to_string());
            }
            closed.is_none()
        };
        let mut ran_away = false;
        let paced = match plan.pace {
            Pace::Clock => by_clock(&mut sending, plan.lead, stop, &mut heard),
            Pace::Output => by_output(&mut sending, plan.lead, stop, &mut heard).map(|r| ran_away = r),
            Pace::Unpaced => unpaced(&mut sending, stop, &mut heard),
        };
        shared.over.store(true, Ordering::SeqCst);
        announced.iter().for_each(|a| a.send(&a.deletion));
        paced?;
        let mut state = shared.state();
        for g in state.given.drain(..) {
            heard(&g);
        }
        let ended = match (state.restarted.take(), closed) {
            (Some(why), _) => Ended::Restarted(why),
            _ if ran_away => Ended::Unpaced,
            _ if stop.load(Ordering::SeqCst) => Ended::Stopped,
            (None, Some(why)) => Ended::Closed(why),
            (None, None) => Ended::Complete,
        };
        let (counts, figures) = (state.run.counts().clone(), state.run.figures());
        let takes = state.run.takes().to_vec();
        drop(state);
        Ok(Outcome {
            counts,
            takes,
            figures,
            ran: began.elapsed(),
            behind: sending.behind,
            ended,
            unsent: sending.unsent,
            unsent_why: sending.unsent_why,
        })
    })
}

/// Hands on a packet's time; `false` once no more are taken.
type Heard<'a> = dyn FnMut(&Given) -> bool + 'a;

fn by_clock(
    sending: &mut Sending,
    lead: Duration,
    stop: &AtomicBool,
    heard: &mut Heard,
) -> Result<(), String> {
    let shared = sending.shared;
    let start = Instant::now();
    let mut given = Vec::new();
    let mut more = true;
    let (mut tick, mut finished) = (0u32, None);
    loop {
        let at = start + PACKET * tick;
        sys::sleep_until(at);
        tick = tick.checked_add(1).ok_or("the run is too long")?;
        if more {
            let behind = at.elapsed();
            more = !stop.load(Ordering::SeqCst) && sending.next()?;
            if more {
                sending.behind = sending.behind.max(behind);
            }
        }
        let now = Instant::now();
        let mut state = shared.state();
        state.give_due(lead, now);
        std::mem::swap(&mut given, &mut state.given);
        let (sent, passed, returned) =
            (state.run.counts().sent, state.run.counts().given, state.run.counts().returned);
        let restarted = state.restarted.is_some();
        drop(state);
        // Once one isn't taken, none after it is.
        let closed = given.drain(..).any(|g| !heard(&g));
        if restarted || closed {
            return Ok(());
        }
        if !more && passed == sent {
            let since = *finished.get_or_insert(now);
            if now - since >= if returned == sent { LINGER } else { GRACE } {
                return Ok(());
            }
        }
    }
}

/// The pace of whatever hears: it is handed a time, and when it has taken it, one more packet
/// goes. `true` if it ended because nothing kept it to a pace.
fn by_output(
    sending: &mut Sending,
    lead: Duration,
    stop: &AtomicBool,
    heard: &mut Heard,
) -> Result<bool, String> {
    let shared = sending.shared;
    let ahead = ahead(lead);
    let start = Instant::now();
    let mut more = true;
    // The lead, read ahead at the pace it will be heard at.
    for tick in 0..ahead as u32 {
        sys::sleep_until(start + PACKET * tick);
        more = more && !stop.load(Ordering::SeqCst) && sending.next()?;
    }
    sys::sleep_until(start + PACKET * ahead as u32);
    let (mut taken, mut mark, mut ran_away) = (0u64, Instant::now(), false);
    while !stop.load(Ordering::SeqCst) {
        let mut state = shared.state();
        if state.restarted.is_some() {
            return Ok(false);
        }
        let given = state.run.give(Instant::now());
        drop(state);
        let Some(given) = given else { break };
        if !heard(&given) {
            break;
        }
        taken += 1;
        if taken.is_multiple_of(GULP) {
            if mark.elapsed() < PACKET * (GULP / 2) as u32 {
                ran_away = true;
                break;
            }
            mark = Instant::now();
        }
        more = more && !stop.load(Ordering::SeqCst) && sending.next()?;
    }
    // What is still on its way for the frames already heard.
    let since = Instant::now();
    while since.elapsed() < GRACE && shared.state().run.counts().lost() > 0 {
        thread::sleep(PACKET);
    }
    thread::sleep(LINGER);
    Ok(ran_away)
}

fn unpaced(sending: &mut Sending, stop: &AtomicBool, heard: &mut Heard) -> Result<(), String> {
    let shared = sending.shared;
    let mut more = true;
    loop {
        more = more && !stop.load(Ordering::SeqCst) && sending.next()?;
        let mut state = shared.state();
        let out = state.run.counts().sent - state.run.counts().given;
        if state.restarted.is_some() || (out == 0 && !more) {
            break;
        }
        if out >= IN_FLIGHT || !more {
            (state, _) = shared
                .came
                .wait_timeout_while(state, PATIENCE, |s| s.restarted.is_none() && !s.run.next_is_back())
                .expect("a thread of the run panicked");
            let g = state.run.give(Instant::now());
            drop(state);
            if g.is_some_and(|g| !heard(&g)) {
                break;
            }
        }
    }
    thread::sleep(LINGER);
    Ok(())
}
