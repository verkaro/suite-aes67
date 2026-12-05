//! A relay between the sender and a box, on `127.0.0.1`, that does to chosen packets what a
//! network might. Packets are chosen by their place in the run, from their timestamps, counted
//! from the first to go out.

use std::net::{SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use a67_return::audio::FRAMES;
use a67_wire::header;

use super::{local, v4};

/// What is done to a return on its way back.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fault {
    Pass,
    Drop,
    /// Sent twice.
    Twice,
    /// Held until the return of that packet has gone by.
    Behind(u64),
    Delay(Duration),
    /// One bit of its last sample turned.
    Spoil,
}

pub struct Relay {
    /// Where the sender is to send.
    pub at: SocketAddrV4,
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

fn place(packet: &[u8], first: u32) -> u64 {
    (header(packet).unwrap().timestamp.wrapping_sub(first) / FRAMES as u32) as u64
}

fn quick(socket: &UdpSocket) {
    socket.set_read_timeout(Some(Duration::from_millis(2))).unwrap();
}

impl Relay {
    /// A relay to the box at `to`, for one run. `out` says whether a packet on its way out gets
    /// there; `back` what happens to its return.
    pub fn start(
        to: SocketAddrV4,
        out: impl Fn(u64) -> bool + Send + 'static,
        back: impl Fn(u64) -> Fault + Send + 'static,
    ) -> Relay {
        let (front, rear) = (local(), local());
        quick(&front);
        quick(&rear);
        let at = v4(&front);
        let stop = Arc::new(AtomicBool::new(false));
        let sender: Arc<Mutex<Option<SocketAddr>>> = Arc::default();
        let first: Arc<OnceLock<u32>> = Arc::default();
        let outward = {
            let first = first.clone();
            let (front, rear) = (front.try_clone().unwrap(), rear.try_clone().unwrap());
            let (stop, sender) = (stop.clone(), sender.clone());
            thread::spawn(move || {
                let mut buf = [0u8; 2048];
                while !stop.load(Ordering::SeqCst) {
                    if let Ok((n, from)) = front.recv_from(&mut buf) {
                        *sender.lock().unwrap() = Some(from);
                        let first = *first.get_or_init(|| header(&buf[..n]).unwrap().timestamp);
                        if out(place(&buf[..n], first)) {
                            rear.send_to(&buf[..n], to).unwrap();
                        }
                    }
                }
            })
        };
        let homeward = {
            let stop = stop.clone();
            thread::spawn(move || {
                let mut buf = [0u8; 2048];
                let mut delayed: Vec<(Instant, Vec<u8>)> = Vec::new();
                let mut behind: Vec<(u64, Vec<u8>)> = Vec::new();
                while !stop.load(Ordering::SeqCst) {
                    let Some(home) = *sender.lock().unwrap() else {
                        thread::sleep(Duration::from_millis(1));
                        continue;
                    };
                    let send = |p: &[u8]| {
                        let _ = front.send_to(p, home);
                    };
                    if let Ok(n) = rear.recv(&mut buf) {
                        let mut packet = buf[..n].to_vec();
                        let here = place(&packet, *first.get().expect("something went out"));
                        match back(here) {
                            Fault::Pass => send(&packet),
                            Fault::Drop => {}
                            Fault::Twice => {
                                send(&packet);
                                send(&packet);
                            }
                            Fault::Behind(other) => behind.push((other, packet)),
                            Fault::Delay(by) => delayed.push((Instant::now() + by, packet)),
                            Fault::Spoil => {
                                *packet.last_mut().unwrap() ^= 1;
                                send(&packet);
                            }
                        }
                        behind.retain(|(after, p)| {
                            let due = *after == here;
                            if due {
                                send(p);
                            }
                            !due
                        });
                    }
                    delayed.retain(|(at, p)| {
                        let due = *at <= Instant::now();
                        if due {
                            send(p);
                        }
                        !due
                    });
                }
            })
        };
        Relay { at, stop, threads: vec![outward, homeward] }
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.threads.drain(..).for_each(|t| t.join().unwrap());
    }
}
